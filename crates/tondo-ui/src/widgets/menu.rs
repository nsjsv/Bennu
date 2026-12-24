//! 菜单：右键菜单、下拉框的菜单、子菜单。每个菜单是自己一块弹出的面，能超出窗口。指针移上去
//! 高亮，有子菜单的一行移上去就打开；已经开着别的子菜单时，指针正往子菜单那边走就先不换（斜着
//! 划过去不被路过的行抢走），不是往那边走就马上换；键盘上下选、回车点、右键进子菜单、左键退出来。
//! 行比能占的高度多时在菜单里滚；滚轮只滚菜单，不交给后面的窗口。

use std::rc::Rc;
use std::time::Duration;

use tondo::accesskit::{self, Node, Role, Toggled};
use tondo::{FontWeight, Key, KeyInput, Painter, PointerButton, PointerShape, Rect, TextLine};

use super::appear::{Appear, Appearance};
use super::icon::{draw_icon, Icon};
use super::menu_item::{Action, Leading, Mark, MenuItem};
use super::press::hand;
use super::scroller::{Scroller, GUTTER};
use super::type_ahead::TypeAhead;
use crate::element::Element;
use crate::glow::{Glow, Look, Parking, Spot};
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
/// 名字和右边的快捷键之间至少空多少。
const SHORTCUT_GAP: f32 = 28.0;
/// 标签颜色的小圆点多大。
const DOT: f32 = 10.0;
const SHADOW_SIGMA: f32 = 12.0;
const SHADOW_OFFSET: f32 = 4.0;
/// 出来时从锚点那边滑多远（逻辑像素）。
const SLIDE: f32 = -6.0;
/// 指针往开着的子菜单走、路过别的行时，在那一行上停这么久才换过去。
const SWITCH_DELAY: Duration = Duration::from_millis(180);
/// 菜单的高光里「开菜单的控件」的编号：不和哪一行撞上。
const OPENER: usize = usize::MAX;
/// 下拉框的选项列表最高多高（逻辑像素）：项多时不铺满窗口，多的在里面滚，露出半行看得出还有。
const OPTIONS_TALLEST: f32 = 400.0;
/// 下拉框点开时高光从按下的地方出来：一开始是这么大的一个圆点（直径，逻辑像素）。
const LAUNCH_DOT: f32 = 16.0;
/// 滚轮一格滚三行。
const WHEEL_STEP: f64 = 3.0 * ITEM_HEIGHT as f64;

/// 菜单里这一下当哪个键用；`None` 是照键本来的意思。
pub(super) type MenuKeys<S> = Rc<dyn Fn(&S, &KeyInput) -> Option<Key>>;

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
    /// 应用另外定的键（[`super::context_menu::ContextMenu::keys`]），子菜单里也一样。
    keys: Option<MenuKeys<S>>,
    shaped: Option<(f32, Vec<RowText>)>,
    /// 上次排出来多宽（逻辑像素）：子菜单锚在整行上。
    width: f32,
    appear: Appear,
    painted: Appearance,
    /// 高亮：和窗口的悬停底是同一套（[`crate::glow`]，2026-12-14 用户：「高光应该和主体使用一个。倒是可以从
    /// 圈选的当前项分裂出来」「我想的是从圈选的项分裂」）。开菜单的控件（下拉框、输入框）开着菜单时一直被窗口
    /// 的悬停底包着，菜单里的高光从它那里分出来、回到它那里；开它的控件没有悬停底（右键菜单）时在原地淡入。
    glow: Glow<usize>,
    /// 开菜单的控件被包着的样子（菜单自己的坐标，在菜单外面）：高光停的地方，编号是 [`OPENER`]。
    opener: Option<Spot>,
    /// 合成器摆好了这块菜单：这之前不知道开它的控件在哪，高光先不出来。
    placed: bool,
    painted_glow: Option<Look>,
    /// 行的圆角（物理像素，上次排版的）。
    row_radius: f32,
    /// 行比能占的高度多时上下滚（滚轮、触控板、拖滑块、键盘选到看不见的行）。
    scroller: Scroller,
    /// 最高多高（逻辑像素）；窗口更矮时到窗口那么高。
    tallest: f32,
    /// 上次排版的结果：行往上挪了多少（物理像素）、整块多大、右边有没有滚动条。行在哪、指针下是哪行都按它。
    shift: i32,
    size: (i32, i32),
    scrolls: bool,
    /// 指针在菜单上的位置（物理像素，相对菜单左上角）：滚的时候行从指针下面滑过，高亮跟着换。
    local_pointer: Option<(f64, f64)>,
    /// 还没排过：头一次排时把打勾的那项滚到中间（下拉框打开时看得见选着的）。
    fresh: bool,
    /// 直接打字跳到以它开头的那一项。
    type_ahead: TypeAhead,
    /// 按开菜单的地方（开它的控件所在的面上的物理像素）：高光头一回从这里出来，用过就清掉。
    launch: Option<(f64, f64)>,
}

/// 一行里排好的字：名字、快捷键。
struct RowText {
    label: TextLine,
    shortcut: Option<TextLine>,
}

/// 新开的一块菜单。`first_active` 是键盘打开的：先高亮第一行能点的。
pub(crate) fn menu_panel<S: 'static>(
    items: Vec<MenuItem<S>>,
    anchor: Anchor,
    first_active: bool,
) -> Element<S> {
    keyed_menu_panel(items, anchor, first_active, None)
}

/// 同 [`menu_panel`]，`keys` 是应用另外定的键。
pub(super) fn keyed_menu_panel<S: 'static>(
    items: Vec<MenuItem<S>>,
    anchor: Anchor,
    first_active: bool,
    keys: Option<MenuKeys<S>>,
) -> Element<S> {
    let active = first_active
        .then(|| items.iter().position(MenuItem::enabled))
        .flatten();
    let mut panel = panel(items, anchor, active, f32::INFINITY);
    panel.keys = keys;
    Element::new(panel)
}

/// 下拉框的选项：最高 [`OPTIONS_TALLEST`]；打开时高亮选着的那项，键盘从它往上下选。指针点开的（`launch` 是按下的
/// 地方）高光从那里出来、飞到选着的那项上，键盘开的从下拉框那里出来。
pub(crate) fn options_panel<S: 'static>(
    items: Vec<MenuItem<S>>,
    anchor: Anchor,
    launch: Option<(f64, f64)>,
) -> Element<S> {
    let active = items.iter().position(|item| item.mark == Some(Mark::Check));
    let mut panel = panel(items, anchor, active, OPTIONS_TALLEST);
    panel.launch = launch;
    Element::new(panel)
}

fn panel<S: 'static>(
    items: Vec<MenuItem<S>>,
    anchor: Anchor,
    active: Option<usize>,
    tallest: f32,
) -> MenuPanel<S> {
    let mut appear = Appear::hidden();
    appear.come();
    MenuPanel {
        items,
        anchor,
        active,
        open: None,
        pending: None,
        hovered: false,
        pointer: None,
        keyboard: false,
        keys: None,
        shaped: None,
        width: MIN_WIDTH,
        appear,
        painted: Appearance::HIDDEN,
        glow: Glow::new(),
        opener: None,
        placed: false,
        painted_glow: None,
        row_radius: 0.0,
        scroller: Scroller::new(tondo::Axis::Vertical),
        tallest,
        shift: 0,
        size: (0, 0),
        scrolls: false,
        local_pointer: None,
        fresh: true,
        type_ahead: TypeAhead::default(),
        launch: None,
    }
}

impl<S: 'static> MenuPanel<S> {
    fn row_height(item: &MenuItem<S>) -> f32 {
        if item.separator {
            SEPARATOR_HEIGHT
        } else {
            ITEM_HEIGHT
        }
    }

    /// 第 `index` 行在所有行里从多高开始（逻辑像素，不算上面的内边距、不算滚）。
    fn row_top(&self, index: usize) -> f32 {
        self.items[..index].iter().map(Self::row_height).sum()
    }

    /// 第 `index` 行在菜单里的范围（物理像素，相对菜单左上角，滚过的算上）。有滚动条时行让出它那一条。
    fn row(&self, index: usize, width: i32, scale: f32) -> Rect {
        let px = |logical: f32| (logical * scale).round() as i32;
        let top = PADDING + self.row_top(index);
        let padding = px(PADDING);
        let right = if self.scrolls { px(GUTTER) } else { padding };
        Rect::new(
            padding,
            px(top) - self.shift,
            width - padding - right,
            px(top + Self::row_height(&self.items[index])) - px(top),
        )
    }

    /// 上下内边距之间、露出行的那一块（物理像素，相对菜单左上角）。
    fn viewport(&self, scale: f32) -> Rect {
        let padding = (PADDING * scale).round() as i32;
        Rect::from_edges(0, padding, self.size.0, self.size.1 - padding)
    }

    /// 菜单上 `local`（物理像素，相对菜单左上角）那里是哪一行：滚出去、被内边距盖住的行点不到。
    fn row_under(&self, (x, y): (f64, f64), scale: f32) -> Option<usize> {
        if !self.viewport(scale).contains(x, y) {
            return None;
        }
        (0..self.items.len()).find(|index| self.row(*index, self.size.0, scale).contains(x, y))
    }

    /// 键盘选到的那一行滑到看得见。
    fn reveal(&mut self, index: Option<usize>) {
        if let Some(index) = index {
            let top = f64::from(self.row_top(index));
            let height = f64::from(Self::row_height(&self.items[index]));
            self.scroller.reveal(top, top + height);
        }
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

    /// 点了第 `index` 行：做它的事（要勾上、去掉的菜单留着，别的收起所有菜单）；没有自己的事的打开子菜单。
    fn press(&mut self, index: usize, cx: &mut EventCx<'_, S>) {
        match self.items[index].action.clone() {
            Some(Action::App(action)) => {
                cx.update(|app| action(app));
                cx.close_menus();
            }
            Some(Action::Toggle(action)) => cx.update(|app| action(app)),
            Some(Action::Owner(command)) => {
                cx.command_owner(command);
                cx.close_menus();
            }
            None => self.open_submenu(Some(index), false, cx),
        }
    }

    /// 在第 `index` 行上按了回车：有子菜单就进去，没有就和点它一样。
    fn enter(&mut self, index: usize, cx: &mut EventCx<'_, S>) {
        match self.items[index].submenu.is_empty() {
            true => self.press(index, cx),
            false => self.open_submenu(Some(index), true, cx),
        }
    }

    /// 这一下是哪个键：应用另外定了的照它的。
    fn key_meant(&self, input: &KeyInput, cx: &EventCx<'_, S>) -> Key {
        self.keys
            .as_ref()
            .and_then(|keys| keys(cx.app(), input))
            .unwrap_or(input.key)
    }

    /// 按键打出了字（没按着 Ctrl、Alt）：交给直接打字找，找到就高亮、滚到看得见。返回是不是当成了打字。
    fn typed_search(&mut self, input: &KeyInput, cx: &mut EventCx<'_, S>) -> bool {
        let Some(text) = input.text.as_deref() else {
            return false;
        };
        let modified = input.modifiers.ctrl || input.modifiers.alt;
        let control = text.chars().any(char::is_control);
        let starts_with_space = text == " " && !self.type_ahead.typing(cx.now());
        if modified || control || starts_with_space {
            return false;
        }
        let labels: Vec<Option<&str>> = self
            .items
            .iter()
            .map(|item| item.enabled().then_some(item.label.as_str()))
            .collect();
        let found = self.type_ahead.find(text, cx.now(), self.active, &labels);
        if found.is_some() {
            self.highlight(found, cx);
            self.reveal(found);
        }
        true
    }

    fn highlight(&mut self, index: Option<usize>, cx: &mut EventCx<'_, S>) {
        if self.active != index {
            self.active = index;
            self.aim_glow(cx.scale());
            cx.invalidate(Change::PAINT | Change::ACCESS);
        }
    }

    /// 告诉高亮现在指着哪一行（指针下面的、键盘选到的）、开菜单的控件和各行在哪（菜单左上角起的物理像素，
    /// 滚过的算上）。合成器摆好菜单以前不知道开它的控件在哪，先不动。
    fn aim_glow(&mut self, scale: f32) {
        if !self.placed {
            return;
        }
        let (width, radius, visible) = (self.size.0, self.row_radius, self.viewport(scale));
        let mut glow = std::mem::replace(&mut self.glow, Glow::new());
        let place = |index: usize| {
            if index == OPENER {
                return self.opener.map(|spot| (spot, visible));
            }
            self.items.get(index)?.enabled().then(|| {
                let spot = Spot {
                    rect: self.row(index, width, scale),
                    radius,
                    ring: None,
                };
                (spot, visible)
            })
        };
        let pointed = self.active.map(|index| (index, Parking::Elsewhere));
        let opener = self.opener.map(|_| OPENER);
        glow.aim(pointed, opener, &place, visible, scale);
        self.glow = glow;
    }
}

#[cfg(test)]
impl<S: 'static> MenuPanel<S> {
    /// 菜单里的高光这一帧画在哪（菜单自己的坐标，取整到像素）：跑出去的那一块。
    pub(crate) fn glow_rect(&self) -> Option<Rect> {
        self.painted_glow.and_then(|look| look.rects()[1])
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
                let toggled = item.mark.map(|mark| match mark {
                    Mark::Check => Toggled::True,
                    Mark::Dash => Toggled::Mixed,
                });
                let mut node = match toggled {
                    Some(toggled) => {
                        let mut node = Node::new(Role::MenuItemCheckBox);
                        node.set_toggled(toggled);
                        node
                    }
                    None => Node::new(Role::MenuItem),
                };
                node.set_label(item.label.as_str());
                if let Some(keys) = &item.shortcut {
                    node.set_keyboard_shortcut(keys.as_str());
                }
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
        let mut change = Change::layout_if(&self.anchor, &incoming.anchor)
            | Change::layout_if(&self.tallest, &incoming.tallest);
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
        self.tallest = incoming.tallest;
        self.keys = incoming.keys;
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
        let size = cx.font_px(cx.theme().text.body);
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let small = cx.font_px(cx.theme().text.caption);
            let text = cx.text();
            let lines = self
                .items
                .iter()
                .map(|item| RowText {
                    label: text.line(&item.label, size, FontWeight::Regular),
                    shortcut: item
                        .shortcut
                        .as_ref()
                        .map(|keys| text.line(keys, small, FontWeight::Regular)),
                })
                .collect();
            self.shaped = Some((size, lines));
        }
        let (_, lines) = self.shaped.as_ref().expect("刚排好");
        let widest = lines
            .iter()
            .map(|line| {
                let keys = line.shortcut.as_ref();
                line.label.width() + keys.map_or(0.0, |keys| cx.px(SHORTCUT_GAP) + keys.width())
            })
            .fold(0.0, f32::max)
            .ceil();
        let icons = self.items.iter().any(|item| item.leading.is_some());
        let leading = TEXT_INSET + if icons { ICON + ICON_GAP } else { 0.0 };
        let rows = self.row_top(self.items.len());
        let height = (2.0 * PADDING + rows)
            .min(self.tallest)
            .min(constraints.max.height / scale);
        // 放不下时右边让出滚动条那一条，字的地方不变。
        self.scrolls = height < 2.0 * PADDING + rows;
        let gutter = if self.scrolls { GUTTER - PADDING } else { 0.0 };
        let width =
            (widest + cx.px(2.0 * PADDING + leading + TRAILING + gutter)).max(cx.px(MIN_WIDTH));
        let own = constraints.fit(Frame::default(), Extent::new(width, cx.px(height)), scale);
        self.width = own.width / scale;
        self.size = (own.width.round() as i32, own.height.round() as i32);
        let viewport = f64::from(own.height / scale - 2.0 * PADDING);
        if std::mem::take(&mut self.fresh) {
            if let Some(index) = self
                .items
                .iter()
                .position(|item| item.mark == Some(Mark::Check))
            {
                let middle = self.row_top(index) + Self::row_height(&self.items[index]) / 2.0;
                self.scroller.hold(f64::from(middle) - viewport / 2.0);
            }
        }
        let shift = self.scroller.arrange(f64::from(rows), viewport, scale) as i32;
        // 滚动条在右边让出来的那一条里；放得下时这一条是空的，没有滑块。
        let bar = match self.scrolls {
            true => cx.px(GUTTER).round() as i32,
            false => 0,
        };
        let visible = self.viewport(scale);
        let bar = Rect::from_edges(self.size.0 - bar, visible.y, self.size.0, visible.bottom());
        self.scroller.set_gutter(bar);
        // 滚轮滚的时候行从指针下面滑过：高亮换成现在指针下面那一行。
        if shift != self.shift {
            self.shift = shift;
            if let Some(local) = self.local_pointer {
                let under = self
                    .row_under(local, scale)
                    .filter(|index| self.items[*index].enabled());
                if self.active != under {
                    self.active = under;
                    self.glow.content_moved();
                    cx.animate();
                }
            }
        }
        self.row_radius = cx.px(cx.theme().radius.inner);
        self.placed = cx.popup_placed();
        self.opener = cx.opener_spot();
        let launched = self.launch.filter(|_| self.placed);
        if let Some((x, y)) = launched {
            self.launch = None;
            let radius = cx.px(LAUNCH_DOT / 2.0).round() as i32;
            let dot = Rect::new(
                x.round() as i32 - radius,
                y.round() as i32 - radius,
                2 * radius,
                2 * radius,
            );
            if let Some(rect) = cx.menu_local(dot) {
                let spot = Spot {
                    rect,
                    radius: radius as f32,
                    ring: None,
                };
                self.glow.depart_from(spot, scale);
            }
        }
        self.aim_glow(scale);
        // 刚出门这一帧就画在出发的地方：等推了一帧动画再记的话，一起步走出的那三成先没了。
        if launched.is_some() {
            self.painted_glow = self.glow.look();
        }
        // 子菜单换成现在开着的那一行的（开着、换了一行、收了）。
        let submenu = self.open.map(|index| self.submenu_of(index, self.keyboard));
        cx.set_float(submenu);
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        if !cx.composited {
            // 圆角外面、淡到一半的底都会是黑的：画成方的，底从第一帧起就不透明，只有里面的字淡进淡出。没有
            // 阴影，靠一圈细边和后面分开。
            painter.fill_rect(cx.bounds, palette.popover);
            painter.stroke_rounded_rect(cx.bounds, 0.0, cx.px(1.0).round(), palette.outline);
        }
        if self.painted == Appearance::HIDDEN {
            return;
        }
        let alpha = self.painted.opacity();
        let bounds = cx.bounds.translate(0, self.painted.offset(cx.px(SLIDE)));
        if cx.composited {
            let radius = cx.px(cx.theme.radius.popover);
            let shadow = palette.shadow.with_alpha(palette.shadow.a * alpha);
            painter.draw_shadow(
                bounds,
                cx.px(SHADOW_OFFSET).round() as i32,
                radius,
                cx.px(SHADOW_SIGMA),
                shadow,
            );
            painter.fill_rounded_rect(bounds, radius, palette.popover.with_alpha(alpha));
        }
        let Some((_, lines)) = &self.shaped else {
            return;
        };
        let icons = self.items.iter().any(|item| item.leading.is_some());
        let px = |logical: f32| (logical * cx.scale).round() as i32;
        // 滚到一半的行在上下内边距那里切齐；滚出去的不画（几百个字体的列表也只画露出来的十来行）。
        let visible = self.viewport(cx.scale).translate(bounds.x, bounds.y);
        if let Some((thumb, color)) = self.scroller.drawn_thumb(palette) {
            let thumb = thumb.translate(bounds.x, bounds.y);
            let color = color.with_alpha(color.a * alpha);
            painter.fill_rounded_rect(thumb, thumb.width as f32 / 2.0, color);
        }
        let painter = &mut painter.clipped(visible);
        if let Some(look) = self.painted_glow {
            // 高亮按菜单左上角排的：挪到面上。停在开菜单的控件那里的那一块在菜单外面，窗口自己画。
            let (left, top) = (bounds.x as f32, bounds.y as f32);
            look.without_park()
                .placed(|x| left + x, |y| top + y)
                .paint(painter, visible, cx.theme, alpha);
        }
        for (index, (item, line)) in self.items.iter().zip(lines).enumerate() {
            let row = self
                .row(index, bounds.width, cx.scale)
                .translate(bounds.x, bounds.y);
            if row.bottom() <= visible.y || row.y >= visible.bottom() {
                continue;
            }
            if item.separator {
                let y = row.y + row.height / 2;
                painter.fill_rect(
                    Rect::new(row.x + px(8.0), y, row.width - px(16.0), px(1.0).max(1)),
                    palette.outline.faded(0.5 * alpha),
                );
                continue;
            }
            let ink = if item.enabled() {
                palette.text
            } else {
                palette.faint
            };
            let mut x = row.x + px(TEXT_INSET);
            let icon = px(ICON);
            let icon_frame = |x: i32| Rect::new(x, row.y + (row.height - icon) / 2, icon, icon);
            match &item.leading {
                Some(Leading::Icon(glyph)) => draw_icon(
                    painter,
                    glyph,
                    icon_frame(x),
                    palette.muted.with_alpha(alpha),
                ),
                Some(Leading::Dot(dot)) => {
                    let color = dot.color(palette);
                    let center = (
                        x as f32 + icon as f32 / 2.0,
                        row.y as f32 + row.height as f32 / 2.0,
                    );
                    let radius = cx.px(DOT / 2.0);
                    painter.fill_circle(center, radius, color.with_alpha(color.a * alpha));
                }
                None => {}
            }
            if icons {
                x += px(ICON + ICON_GAP);
            }
            let middle = |line: &TextLine| {
                row.y + ((row.height as f32 - line.height()) / 2.0).round() as i32
            };
            let (label, y) = (&line.label, middle(&line.label));
            label.draw(painter, cx.text, x, y, ink.with_alpha(alpha));
            let trailing = match (item.submenu.is_empty(), item.mark) {
                (false, _) => Some((Icon::ChevronRight, palette.muted)),
                (true, Some(Mark::Check)) => Some((Icon::Check, palette.accent)),
                (true, Some(Mark::Dash)) => Some((Icon::Minimize, palette.accent)),
                (true, None) => None,
            };
            let mut right = row.right() - px(TEXT_INSET);
            if let Some((glyph, color)) = trailing {
                let frame = icon_frame(row.right() - px(8.0) - icon);
                draw_icon(painter, &glyph, frame, color.with_alpha(alpha));
                right = frame.x - px(4.0);
            }
            if let Some(keys) = &line.shortcut {
                let x = right - keys.width().ceil() as i32;
                keys.draw(
                    painter,
                    cx.text,
                    x,
                    middle(keys),
                    palette.muted.with_alpha(alpha),
                );
            }
        }
    }

    fn reach(&self) -> f32 {
        3.0 * SHADOW_SIGMA + SHADOW_OFFSET + SLIDE.abs() + 1.0
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let (bounds, scale) = (cx.bounds(), cx.scale());
        let local = |x: f64, y: f64| (x - f64::from(bounds.x), y - f64::from(bounds.y));
        // 滚动条上的按、拖先给滚动。滚轮滚了：开着的子菜单锚着的那一行挪走了，收起。
        if self.scroller.event(event, cx, WHEEL_STEP) == Status::Handled {
            if let Event::Scroll { .. } = event {
                self.open_submenu(None, false, cx);
            }
            cx.invalidate(Change::PAINT);
            return Status::Handled;
        }
        match event {
            Event::Activate(Pressed::Part(index)) => {
                if self.items.get(*index).is_some_and(MenuItem::enabled) {
                    self.press(*index, cx);
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                // 灰的行、分隔线、上下的空白上都不高亮；有子菜单的才去开它的子菜单。
                self.local_pointer = Some(local(*x, *y));
                let row = self
                    .row_under(local(*x, *y), scale)
                    .filter(|index| self.items[*index].enabled());
                self.highlight(row, cx);
                self.glow.pointer_moved();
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
                    self.local_pointer = None;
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
                    .row_under(local(*x, *y), scale)
                    .filter(|index| self.items[*index].enabled())
                {
                    self.press(index, cx);
                }
                Status::Handled
            }
            Event::PointerPressed { .. } | Event::PointerReleased { .. } => Status::Handled,
            // 菜单是自己一块面，盖在窗口上：滚不动（放得下）也不往后交，后面的内容不跟着滚。
            Event::Scroll { .. } => Status::Handled,
            Event::Key(input) => match self.key_meant(input, cx) {
                key @ (Key::Down | Key::Up) => {
                    let next = self.step(key == Key::Down);
                    self.highlight(next, cx);
                    self.reveal(next);
                    Status::Handled
                }
                // Home、End 到头一项、最后一项（跳过灰掉的）。
                key @ (Key::Home | Key::End) => {
                    let enabled = |index: &usize| self.items[*index].enabled();
                    let next = match key {
                        Key::Home => (0..self.items.len()).find(enabled),
                        _ => (0..self.items.len()).rev().find(enabled),
                    };
                    self.highlight(next, cx);
                    self.reveal(next);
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
                // 打字跳到以它开头的那一项；正在打着时空格也算字（「Noto Sans」）。
                _ if self.typed_search(input, cx) => Status::Handled,
                // 空格和回车一样按下高亮的那一项。
                _ if input.key == Key::Enter || input.text.as_deref() == Some(" ") => {
                    if let Some(index) = self.active {
                        self.enter(index, cx);
                    }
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

    fn pointer_shape(&self) -> PointerShape {
        hand(self.hovered && self.active.is_some())
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.appear.step(seconds);
        self.glow.step(seconds);
        let look = (self.appear.look(), self.glow.look());
        let mut change = Change::paint_if(&(self.painted, self.painted_glow), &look);
        (self.painted, self.painted_glow) = look;
        // 行是自己画的：滚到新的位置要重排（记下挪了多少）、重画。
        let scrolled = self.scroller.animate(seconds);
        if scrolled.change.relayouts() {
            change |= Change::LAYOUT | Change::PAINT;
        }
        Animation {
            change,
            running: !self.appear.is_settled() || self.glow.is_running() || scrolled.running,
            ..Animation::IDLE
        }
    }

    fn animate_out(&mut self) {
        self.appear.leave();
    }
}

#[path = "menu_submenu.rs"]
mod submenu;
