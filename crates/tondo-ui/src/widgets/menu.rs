//! 菜单：右键菜单、下拉框的菜单、子菜单。每个菜单是自己一块弹出的面，能超出窗口。指针移上去
//! 高亮，有子菜单的一行移上去就打开；已经开着别的子菜单时，指针正往子菜单那边走就先不换（斜着
//! 划过去不被路过的行抢走），不是往那边走就马上换；键盘上下选、回车点、右键进子菜单、左键退出来。

use std::rc::Rc;
use std::time::Duration;

use tondo::accesskit::{self, Node, Role, Toggled};
use tondo::{
    FontWeight, Key, Painter, PointerButton, PopupSide, Rect, Spring, SpringParams, TextLine,
};

use super::icon::{draw_icon, Icon};
use super::jelly::{pop_scale, JellyPop};
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    access_rect, newer, AccessCx, Anchor, Animation, Change, Children, Event, EventCx, Layer,
    LayoutCx, PaintCx, Pressed, Status, Widget,
};

/// 尺寸（逻辑像素）。
const ITEM_HEIGHT: f32 = 34.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const PADDING: f32 = 6.0;
const MIN_WIDTH: f32 = 168.0;
/// 字离左边多远；有图标时图标在这里，字往后挪。
const TEXT_INSET: f32 = 12.0;
const ICON: f32 = 18.0;
const ICON_GAP: f32 = 10.0;
/// 右边的勾、子菜单箭头占多宽。
const TRAILING: f32 = 30.0;
const SHADOW_SIGMA: f32 = 12.0;
const SHADOW_OFFSET: f32 = 4.0;
/// 弹出时冲过头最多大出去多少（逻辑像素）：面四周留了这么一圈，二十来行的菜单冲过头也不会被切掉。
const POP_ROOM: f32 = 16.0;
/// 指针往开着的子菜单走、路过别的行时，在那一行上停这么久才换过去。
const SWITCH_DELAY: Duration = Duration::from_millis(180);

/// 点了以后做的事。
enum Action<S> {
    /// 改应用状态。
    App(Rc<dyn Fn(&mut S)>),
    /// 交回开这个菜单的控件（[`Event::Command`]）：控件自己带的菜单（输入框、能选的字的复制、全选），要做的事
    /// 在控件里，不在应用状态里。
    Owner(u32),
}

// 派生的要 `S: Clone`，应用状态不必能克隆。
impl<S> Clone for Action<S> {
    fn clone(&self) -> Self {
        match self {
            Self::App(action) => Self::App(Rc::clone(action)),
            Self::Owner(command) => Self::Owner(*command),
        }
    }
}

/// 菜单里的一项。
pub struct MenuItem<S: 'static> {
    label: String,
    icon: Option<Icon>,
    checked: bool,
    action: Option<Action<S>>,
    submenu: Vec<MenuItem<S>>,
    separator: bool,
}

impl<S: 'static> Clone for MenuItem<S> {
    fn clone(&self) -> Self {
        Self {
            label: self.label.clone(),
            icon: self.icon,
            checked: self.checked,
            action: self.action.clone(),
            submenu: self.submenu.clone(),
            separator: self.separator,
        }
    }
}

/// 一项：`menu_item("打开").on_press(|app| …)`。不给 `on_press`、也没有子菜单的是灰的、点不了。
pub fn menu_item<S: 'static>(label: impl Into<String>) -> MenuItem<S> {
    MenuItem {
        label: label.into(),
        icon: None,
        checked: false,
        action: None,
        submenu: Vec::new(),
        separator: false,
    }
}

/// 一道分隔线。
pub fn separator<S: 'static>() -> MenuItem<S> {
    MenuItem {
        separator: true,
        ..menu_item("")
    }
}

impl<S: 'static> MenuItem<S> {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 右边打一个勾（下拉框里选中的那项、开着的选项）。
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.action = Some(Action::App(Rc::new(action)));
        self
    }

    /// 点了交回开菜单的控件：它收到 [`Event::Command`]`(command)`。
    pub(crate) fn command(mut self, command: u32) -> Self {
        self.action = Some(Action::Owner(command));
        self
    }

    pub fn submenu(mut self, items: Vec<MenuItem<S>>) -> Self {
        self.submenu = items;
        self
    }

    fn enabled(&self) -> bool {
        !self.separator && (self.action.is_some() || !self.submenu.is_empty())
    }

    /// 画出来的样子（比较变没变用）。
    fn look(&self) -> (String, Option<Icon>, bool, bool, bool, bool) {
        (
            self.label.clone(),
            self.icon,
            self.checked,
            self.separator,
            self.enabled(),
            !self.submenu.is_empty(),
        )
    }
}

/// 一块菜单（挂在打开它的控件下面）。
pub(crate) struct MenuPanel<S: 'static> {
    items: Vec<MenuItem<S>>,
    anchor: Anchor,
    /// 高亮的那一行（指针下面的，或键盘选到的）。
    active: Option<usize>,
    /// 开着子菜单的那一行。
    open: Option<usize>,
    /// 停一下再换的子菜单：`Some(None)` 是要收起。
    pending: Option<Option<usize>>,
    /// 指针在这块菜单上（在它的子菜单里也算）。
    hovered: bool,
    /// 指针上次在这块菜单上的位置：看它往哪走。
    pointer: Option<(f64, f64)>,
    /// 子菜单是键盘打开的：进去时先高亮第一行。
    keyboard: bool,
    shaped: Option<(f32, Vec<TextLine>)>,
    /// 上次排出来多宽（逻辑像素）：子菜单锚在整行上。
    width: f32,
    shown: Spring,
    painted_shown: u8,
    /// 从锚点那个角弹出来的宽、高：从小一点弹到原大，冲过头晃一下再落回。
    pop: JellyPop,
    painted_pop: (i32, i32),
    painted_active: Option<usize>,
}

/// 新开的一块菜单。`first_active` 是键盘打开的：先高亮第一行能点的。
pub(crate) fn menu_panel<S: 'static>(
    items: Vec<MenuItem<S>>,
    anchor: Anchor,
    first_active: bool,
) -> Element<S> {
    let active = first_active
        .then(|| items.iter().position(MenuItem::enabled))
        .flatten();
    let mut shown = Spring::new(0.0, SpringParams::FADE);
    shown.set_target(1.0);
    let mut pop = JellyPop::hidden();
    pop.grow();
    Element::new(MenuPanel {
        items,
        anchor,
        active,
        open: None,
        pending: None,
        hovered: false,
        pointer: None,
        keyboard: false,
        shaped: None,
        width: MIN_WIDTH,
        shown,
        painted_shown: 0,
        painted_pop: pop.look(),
        pop,
        painted_active: active,
    })
}

impl<S: 'static> MenuPanel<S> {
    fn row_height(item: &MenuItem<S>) -> f32 {
        if item.separator {
            SEPARATOR_HEIGHT
        } else {
            ITEM_HEIGHT
        }
    }

    /// 第 `index` 行在菜单里的范围（物理像素，相对菜单左上角）。
    fn row(&self, index: usize, width: i32, scale: f32) -> Rect {
        let px = |logical: f32| (logical * scale).round() as i32;
        let top: f32 = PADDING
            + self.items[..index]
                .iter()
                .map(Self::row_height)
                .sum::<f32>();
        let padding = px(PADDING);
        Rect::new(
            padding,
            px(top),
            width - 2 * padding,
            px(top + Self::row_height(&self.items[index])) - px(top),
        )
    }

    fn row_at(&self, bounds: Rect, x: f64, y: f64, scale: f32) -> Option<usize> {
        if !bounds.contains(x, y) {
            return None;
        }
        (0..self.items.len()).find(|index| {
            let row = self
                .row(*index, bounds.width, scale)
                .translate(bounds.x, bounds.y);
            row.contains(x, y)
        })
    }

    /// 下一行、上一行能点的（转圈）。
    fn step(&self, forward: bool) -> Option<usize> {
        let count = self.items.len();
        let start = self.active.unwrap_or(if forward { count - 1 } else { 0 });
        (1..=count)
            .map(|offset| {
                if forward {
                    (start + offset) % count
                } else {
                    (start + count - offset) % count
                }
            })
            .find(|index| self.items[*index].enabled())
    }

    fn submenu_of(&self, index: usize, keyboard: bool) -> Element<S> {
        let item = &self.items[index];
        let height = Self::row_height(item);
        let top: f32 = PADDING
            + self.items[..index]
                .iter()
                .map(Self::row_height)
                .sum::<f32>();
        let anchor = Anchor {
            area: Some((0.0, top, self.width, height)),
            side: PopupSide::Beside,
        };
        // 按行认：换了一行就是新的一块菜单（新的面、重新淡入），不是把原来那块改成另一行的。
        menu_panel(item.submenu.clone(), anchor, keyboard).key(index)
    }

    /// 指针移到 `to`，下面是 `target`（有子菜单的那一行，或者 `None`）：和开着的一样就不动；
    /// 正往开着的子菜单走就先不换，指针停下来才换；别的情况马上换。
    fn aim(&mut self, to: (f64, f64), target: Option<usize>, cx: &mut EventCx<'_, S>) {
        let heading = self.heading_to_submenu(to, cx.popup_area(), cx.bounds());
        self.pointer = Some(to);
        if target == self.open {
            self.pending = None;
        } else if heading {
            // 每动一下都重新等：一直在往那边走就一直不换。
            self.defer(target, cx);
        } else {
            self.open_submenu(target, false, cx);
        }
    }

    /// 停一下再换成 `target`：到点前指针回来了就作罢。
    fn defer(&mut self, target: Option<usize>, cx: &mut EventCx<'_, S>) {
        self.pending = Some(target);
        cx.wake_after(SWITCH_DELAY);
    }

    /// 指针从上次的位置移到 `to`，是在往开着的子菜单走：`to` 落在上次的位置和子菜单近边两个角
    /// 围成的三角形里。子菜单 `area` 在右边就看它的左边，被翻到左边了就看它的右边。
    fn heading_to_submenu(&self, to: (f64, f64), area: Option<Rect>, bounds: Rect) -> bool {
        let (Some(from), Some(area)) = (self.pointer, area) else {
            return false;
        };
        let edge = if area.x >= bounds.x + bounds.width / 2 {
            area.x
        } else {
            area.right()
        };
        let corner = |y: i32| (f64::from(edge), f64::from(y));
        in_triangle(to, from, corner(area.y), corner(area.bottom()))
    }

    fn open_submenu(&mut self, index: Option<usize>, keyboard: bool, cx: &mut EventCx<'_, S>) {
        self.pending = None;
        let index = index.filter(|index| !self.items[*index].submenu.is_empty());
        if self.open != index {
            self.open = index;
            self.keyboard = keyboard;
            cx.invalidate(Change::LAYOUT);
        }
    }

    /// 点了第 `index` 行：有子菜单就打开，能点的做完收起所有菜单。
    fn activate(&mut self, index: usize, keyboard: bool, cx: &mut EventCx<'_, S>) {
        let item = &self.items[index];
        if !item.submenu.is_empty() {
            self.open_submenu(Some(index), keyboard, cx);
        } else if let Some(action) = item.action.clone() {
            match action {
                Action::App(action) => cx.update(|app| action(app)),
                Action::Owner(command) => cx.command_owner(command),
            }
            cx.close_menus();
        }
    }

    fn highlight(&mut self, index: Option<usize>, cx: &mut EventCx<'_, S>) {
        if self.active != index {
            self.active = index;
            cx.invalidate(Change::PAINT | Change::ACCESS);
        }
    }
}

impl<S: 'static> Widget<S> for MenuPanel<S> {
    fn accessibility(&self, cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::Menu);
        if let Some(active) = self.active {
            node.set_active_descendant(cx.part(active));
        }
        Some(node)
    }

    /// 一行一块：分隔线也占一块（第几块就是第几行）。
    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        let bounds = cx.bounds();
        self.items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                if item.separator {
                    return Node::new(Role::Splitter);
                }
                let mut node = match item.checked {
                    true => {
                        let mut node = Node::new(Role::MenuItemCheckBox);
                        node.set_toggled(Toggled::True);
                        node
                    }
                    false => Node::new(Role::MenuItem),
                };
                node.set_label(item.label.as_str());
                if !item.submenu.is_empty() {
                    node.set_expanded(self.open == Some(index));
                }
                match item.enabled() {
                    true => node.add_action(accesskit::Action::Click),
                    false => node.set_disabled(),
                }
                let row = self
                    .row(index, bounds.width, cx.scale())
                    .translate(bounds.x, bounds.y);
                node.set_bounds(access_rect(row));
                node
            })
            .collect()
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: MenuPanel<S> = newer(newer_widget);
        let looks =
            |panel: &MenuPanel<S>| panel.items.iter().map(MenuItem::look).collect::<Vec<_>>();
        let mut change = Change::layout_if(&self.anchor, &incoming.anchor);
        if looks(self) != looks(&incoming) {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
            if self.items.len() != incoming.items.len() {
                self.active = None;
                self.open = None;
            }
        }
        self.items = incoming.items;
        self.anchor = incoming.anchor;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(
            self.open
                .map(|index| self.submenu_of(index, self.keyboard))
                .into_iter()
                .collect(),
        )
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Menu(self.anchor))
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let size = cx.font_px(cx.theme().body);
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let text = cx.text();
            let lines = self
                .items
                .iter()
                .map(|item| text.line(&item.label, size, FontWeight::Regular))
                .collect();
            self.shaped = Some((size, lines));
        }
        let (_, lines) = self.shaped.as_ref().expect("刚排好");
        let widest = lines.iter().map(TextLine::width).fold(0.0, f32::max).ceil();
        let icons = self.items.iter().any(|item| item.icon.is_some());
        let leading = TEXT_INSET + if icons { ICON + ICON_GAP } else { 0.0 };
        let width = (widest + cx.px(2.0 * PADDING + leading + TRAILING)).max(cx.px(MIN_WIDTH));
        let height: f32 = 2.0 * PADDING + self.items.iter().map(Self::row_height).sum::<f32>();
        let own = constraints.fit(Frame::default(), Extent::new(width, cx.px(height)), scale);
        self.width = own.width / scale;
        // 子菜单换成现在开着的那一行的（开着、换了一行、收了）。
        let submenu = self.open.map(|index| self.submenu_of(index, self.keyboard));
        cx.set_float(submenu);
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.painted_shown == 0 {
            return;
        }
        let palette = &cx.theme.palette;
        let alpha = f32::from(self.painted_shown) / 255.0;
        // 从锚点那个角（左上）弹出来：整块连同每一行按 `pop` 缩放，字照原来的大小画。
        let bounds = cx.bounds;
        let room = cx.px(POP_ROOM);
        let (pop_x, pop_y) = pop_scale(self.painted_pop);
        let pop_x = pop_x.min(1.0 + room / bounds.width.max(1) as f32);
        let pop_y = pop_y.min(1.0 + room / bounds.height.max(1) as f32);
        let place = |rect: Rect| {
            let map = |value: i32, from: i32, pop: f32| {
                from + ((value - from) as f32 * pop).round() as i32
            };
            Rect::from_edges(
                map(rect.x, bounds.x, pop_x),
                map(rect.y, bounds.y, pop_y),
                map(rect.right(), bounds.x, pop_x),
                map(rect.bottom(), bounds.y, pop_y),
            )
        };
        let radius = cx.px(cx.theme.radius.popover);
        let shadow = palette.shadow.with_alpha(palette.shadow.a * alpha);
        painter.draw_shadow(
            place(bounds),
            cx.px(SHADOW_OFFSET).round() as i32,
            radius,
            cx.px(SHADOW_SIGMA),
            shadow,
        );
        painter.fill_rounded_edges(
            [
                bounds.x as f32,
                bounds.y as f32,
                bounds.x as f32 + bounds.width as f32 * pop_x,
                bounds.y as f32 + bounds.height as f32 * pop_y,
            ],
            radius,
            palette.popover.with_alpha(alpha),
        );
        let Some((_, lines)) = &self.shaped else {
            return;
        };
        let icons = self.items.iter().any(|item| item.icon.is_some());
        let px = |logical: f32| (logical * cx.scale).round() as i32;
        for (index, (item, line)) in self.items.iter().zip(lines).enumerate() {
            let row = place(
                self.row(index, bounds.width, cx.scale)
                    .translate(bounds.x, bounds.y),
            );
            if item.separator {
                let y = row.y + row.height / 2;
                painter.fill_rect(
                    Rect::new(row.x + px(8.0), y, row.width - px(16.0), px(1.0).max(1)),
                    palette.outline.with_alpha(0.5 * alpha),
                );
                continue;
            }
            if self.painted_active == Some(index) {
                painter.fill_rounded_rect(
                    row,
                    cx.px(cx.theme.radius.inner),
                    palette.state_layer(0.08 * alpha),
                );
            }
            let ink = if item.enabled() {
                palette.text
            } else {
                palette.faint
            };
            let mut x = row.x + px(TEXT_INSET);
            let icon = px(ICON);
            let icon_frame = |x: i32| Rect::new(x, row.y + (row.height - icon) / 2, icon, icon);
            if let Some(glyph) = item.icon {
                draw_icon(
                    painter,
                    glyph,
                    icon_frame(x),
                    palette.muted.with_alpha(alpha),
                );
            }
            if icons {
                x += px(ICON + ICON_GAP);
            }
            let y = row.y + ((row.height as f32 - line.height()) / 2.0).round() as i32;
            line.draw(painter, cx.text, x, y, ink.with_alpha(alpha));
            let trailing = icon_frame(row.right() - px(8.0) - icon);
            if !item.submenu.is_empty() {
                draw_icon(
                    painter,
                    Icon::ChevronRight,
                    trailing,
                    palette.muted.with_alpha(alpha),
                );
            } else if item.checked {
                draw_icon(
                    painter,
                    Icon::Check,
                    trailing,
                    palette.accent.with_alpha(alpha),
                );
            }
        }
    }

    fn reach(&self) -> f32 {
        3.0 * SHADOW_SIGMA + SHADOW_OFFSET + POP_ROOM + 1.0
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let (bounds, scale) = (cx.bounds(), cx.scale());
        match event {
            Event::Activate(Pressed::Part(index)) => {
                if self.items.get(*index).is_some_and(MenuItem::enabled) {
                    self.activate(*index, true, cx);
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                // 灰的行、分隔线、上下的空白上都不高亮；有子菜单的才去开它的子菜单。
                let row = self
                    .row_at(bounds, *x, *y, scale)
                    .filter(|index| self.items[*index].enabled());
                self.highlight(row, cx);
                let target = row.filter(|index| !self.items[*index].submenu.is_empty());
                self.aim((*x, *y), target, cx);
                Status::Handled
            }
            Event::Wake => {
                if let Some(target) = self.pending.take() {
                    self.open_submenu(target, false, cx);
                    if !self.hovered {
                        self.highlight(None, cx);
                    }
                }
                Status::Handled
            }
            Event::Hovered(inside) => {
                // 指针走到菜单外面（进了它的子菜单不算走）：子菜单停一下也收起，高亮先留在那一行上。
                // 停的这一下里回来了就不收：从菜单的面移到子菜单的面，中间也先报一下离开。
                self.hovered = *inside;
                if *inside {
                    self.pending = None;
                } else {
                    self.pointer = None;
                    self.highlight(self.open, cx);
                    if self.open.is_some() {
                        self.defer(None, cx);
                    }
                }
                Status::Ignored
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if let Some(index) = self
                    .row_at(bounds, *x, *y, scale)
                    .filter(|index| self.items[*index].enabled())
                {
                    self.activate(index, false, cx);
                }
                Status::Handled
            }
            Event::PointerPressed { .. } | Event::PointerReleased { .. } => Status::Handled,
            Event::Key(input) => match input.key {
                Key::Down | Key::Up => {
                    let next = self.step(input.key == Key::Down);
                    self.highlight(next, cx);
                    Status::Handled
                }
                Key::Enter => {
                    if let Some(index) = self.active {
                        self.activate(index, true, cx);
                    }
                    Status::Handled
                }
                Key::Right => {
                    if let Some(index) = self
                        .active
                        .filter(|index| !self.items[*index].submenu.is_empty())
                    {
                        self.open_submenu(Some(index), true, cx);
                    }
                    Status::Handled
                }
                // 在子菜单里按左：子菜单不管，交给打开它的菜单收起它。
                Key::Left if self.open.is_some() => {
                    self.open_submenu(None, false, cx);
                    Status::Handled
                }
                _ => Status::Ignored,
            },
            Event::Dismiss => {
                self.open_submenu(None, false, cx);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        self.pop.step(seconds);
        let shown = (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        let look = (shown, self.pop.look(), self.active);
        let painted = (self.painted_shown, self.painted_pop, self.painted_active);
        let change = Change::paint_if(&painted, &look);
        (self.painted_shown, self.painted_pop, self.painted_active) = look;
        Animation {
            change,
            running: !self.shown.is_settled() || !self.pop.is_settled(),
            ..Animation::IDLE
        }
    }

    /// 淡出、往锚点那个角缩回一点，比出现快。
    fn animate_out(&mut self) {
        self.shown.retune(SpringParams::FADE_OUT);
        self.shown.set_target(0.0);
        self.pop.shrink();
    }
}

/// `point` 在三角形 `a b c` 里（边上也算）。
fn in_triangle(point: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    let side = |from: (f64, f64), to: (f64, f64)| {
        (to.0 - from.0) * (point.1 - from.1) - (to.1 - from.1) * (point.0 - from.0)
    };
    let sides = [side(a, b), side(b, c), side(c, a)];
    !(sides.iter().any(|side| *side < 0.0) && sides.iter().any(|side| *side > 0.0))
}

type Items<S> = Rc<dyn Fn(&S) -> Vec<MenuItem<S>>>;

/// 右键菜单：在 `content` 上按右键，在指针那里弹出 `items` 给的菜单。
pub struct ContextMenu<S: 'static> {
    content: Option<Element<S>>,
    content_frame: Frame,
    items: Items<S>,
    /// 开着：按下的位置（逻辑像素，相对自己左上角）。
    open_at: Option<(f32, f32)>,
    /// 第几次打开：在别处再点右键是新的一块菜单（新的面、重新淡入），不是把原来那块挪过去。
    opened: u32,
}

/// `items` 在打开时才调：列表里每一行都挂一个右键菜单，没打开的不必每次都生成一遍菜单。
pub fn context_menu<S: 'static>(
    content: impl Into<Element<S>>,
    items: impl Fn(&S) -> Vec<MenuItem<S>> + 'static,
) -> ContextMenu<S> {
    ContextMenu {
        content: Some(content.into()),
        content_frame: Frame::default(),
        items: Rc::new(items),
        open_at: None,
        opened: 0,
    }
}

impl<S: 'static> ContextMenu<S> {
    fn panel(&self, app: &S) -> Option<Element<S>> {
        let (x, y) = self.open_at?;
        let anchor = Anchor {
            area: Some((x, y, 0.0, 0.0)),
            side: PopupSide::Below,
        };
        Some(menu_panel((self.items)(app), anchor, false).key(self.opened))
    }
}

impl<S: 'static> Widget<S> for ContextMenu<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ContextMenu<S> = newer(newer_widget);
        self.content = incoming.content;
        self.items = incoming.items;
        Change::NONE
    }

    fn children(&mut self, app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        self.content_frame = content.widget.frame();
        Children::New(
            [Some(content), self.panel(app)]
                .into_iter()
                .flatten()
                .collect(),
        )
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        let panel = self.panel(cx.app());
        cx.set_float(panel);
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Secondary,
            } => {
                let (bounds, scale) = (cx.bounds(), cx.scale());
                self.opened += 1;
                self.open_at = Some((
                    (x - f64::from(bounds.x)) as f32 / scale,
                    (y - f64::from(bounds.y)) as f32 / scale,
                ));
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            Event::Dismiss => {
                self.open_at = None;
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic ContextMenu);
