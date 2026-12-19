//! 导航列表（侧栏）：分组的小标题和带图标的项，选中块在项之间滑过去。小标题、每一项、选中块都是
//! 子控件：动的时候只重画动了的那几块。悬停底是窗口的（[`crate::glow`]）：侧栏那一块在项之间滑，停在
//! 指针最后经过的那一项上。拖着文件停在能放进去的一项上，那一项自己淡入放得进的样子；能插的那组（收藏）里
//! 停在两项中间的缝上，缝里亮一道线，放下插成新的一项。

use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role};
use tondo::{
    DragOrigin, FontWeight, Key, Painter, PointerButton, PopupSide, Rect, Spring, SpringParams,
    TextLine, Transfer, TransferKinds,
};

use super::icon::{draw_icon, Icon};
use super::jelly::JellySpan;
use super::list::glow::paint_drop_target;
use super::menu::menu_panel;
use super::menu_item::MenuItem;
use super::press::quantize;
use super::text::text;
use crate::element::Element;
use crate::glow::{Parking, Spot};
use crate::theme::{TextSize, Theme, Tone};
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Anchor, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx,
    Pressed, Status, Widget,
};

#[path = "nav_extras.rs"]
mod extras;
#[path = "nav_inserts.rs"]
mod inserts;

/// 尺寸（逻辑像素）。
const TOP: f32 = 4.0;
const CAPTION_HEIGHT: f32 = 30.0;
const ROW_HEIGHT: f32 = 40.0;
const ROW_GAP: f32 = 2.0;
const GROUP_GAP: f32 = 10.0;
/// 没有小标题的组上面多空这么多：组和组只靠留白分开（设置窗口的分类栏），比有小标题时空得少。
const QUIET_GAP: f32 = 12.0;
const INSET: f32 = 16.0;
const ICON: f32 = 20.0;
const ICON_GAP: f32 = 12.0;
/// 能插的那组里一项的上下这么宽算在缝里：放下是插一项，不是放进它。
const INSERT_EDGE: f32 = 8.0;
/// 缝里那道线多粗。
const LINE: f32 = 2.0;

struct Section<T> {
    caption: String,
    entries: Vec<(String, Icon, T)>,
    /// 项下面几行灰字（还没有、读不出来）：不能选，键在项之间走时跳过。
    notes: Vec<String>,
}

/// 每个小标题、每项、每行灰字的顶边（逻辑像素），以及总高。
struct Tops {
    captions: Vec<f32>,
    rows: Vec<f32>,
    notes: Vec<f32>,
    height: f32,
}

type SelectAction<S, T> = Rc<dyn Fn(&mut S, T)>;
type MenuItems<S, T> = Rc<dyn Fn(&S, &T) -> Vec<MenuItem<S>>>;
type ChooseAction<S> = Rc<dyn Fn(&mut S)>;
type Takes<S, T> = Rc<dyn Fn(&S, &T, DragOrigin) -> bool>;
type DropAction<S, T> = Rc<dyn Fn(&mut S, &T, Vec<String>, DragOrigin)>;
type ItemTakes<S> = Rc<dyn Fn(&S, DragOrigin) -> bool>;
type ItemDropAction<S> = Rc<dyn Fn(&mut S, Vec<String>, DragOrigin)>;
type InsertAction<S> = Rc<dyn Fn(&mut S, usize, Vec<String>, DragOrigin)>;

/// 拖来的东西插进第 `section` 组的缝里（[`Nav::inserts`]）：插不插得进、插进第几个以后做什么。
struct Inserts<S> {
    section: usize,
    takes: ItemTakes<S>,
    on_insert: InsertAction<S>,
}

const FILES: TransferKinds = TransferKinds {
    text: false,
    files: true,
    image: false,
};

pub struct Nav<S: 'static, T: 'static> {
    sections: Vec<Section<T>>,
    selected: T,
    action: Option<SelectAction<S, T>>,
    middle: Option<SelectAction<S, T>>,
    menu: Option<MenuItems<S, T>>,
    /// 文件能放进哪几项（[`Nav::drop_into`]）。
    drops: Option<(Takes<S, T>, DropAction<S, T>)>,
    inserts: Option<Inserts<S>>,
    /// 放在第几组小标题右边的控件（[`Nav::section_action`]）；交给树以后只留组号。
    actions: Vec<(usize, Element<S>)>,
    action_sections: Vec<usize>,
    /// 上次排版时拖着能插的东西进了窗口：能插的那组空着也露出小标题当落点。
    revealed: bool,
    /// 拖着停在能插的那组的哪道缝上：第几项的上边，项数是最后一项的下边。
    gap: Option<usize>,
    /// 开着右键菜单：对着哪一项、按在哪（逻辑像素，相对自己左上角）。
    menu_open: Option<(T, (f32, f32))>,
    /// 第几次打开：在别的项上再按右键是新的一块菜单。
    menus_opened: u32,
    frame: Frame,
    /// 选中块的上下边（按行高算，离导航顶几行）：走的时候拉长，到了晃一下。
    pill: JellySpan,
    /// 上次排版放选中块的上下边（物理像素）。
    placed_pill: (i32, i32),
    /// 选中块已经放到过位置：头一次直接放，不从顶上滑下来。
    pill_placed: bool,
    /// 上次排版时的缩放：动画按它换算选中块走到哪个像素。
    scale: f32,
    /// 拿着焦点时按方向键换了项：新选中的那项接过焦点（Tab 只停在选中的那项上，上下键在项之间走）。
    keys_moved: bool,
}

/// 侧栏：`nav(self.place).section("位置", [("主目录", Icon::Home, Place::Home)])`。
pub fn nav<S: 'static, T: PartialEq + Clone + 'static>(selected: T) -> Nav<S, T> {
    Nav {
        sections: Vec::new(),
        selected,
        action: None,
        middle: None,
        menu: None,
        drops: None,
        inserts: None,
        actions: Vec::new(),
        action_sections: Vec::new(),
        revealed: false,
        gap: None,
        menu_open: None,
        menus_opened: 0,
        frame: Frame {
            width: Length::Fixed(212.0),
            height: Length::Hug,
        },
        pill: JellySpan::new(0.0, 1.0),
        placed_pill: (0, 0),
        pill_placed: false,
        scale: 1.0,
        keys_moved: false,
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 一组项，`caption` 是上面的小标题；空的不画小标题，只和上一组隔开一点。
    pub fn section<L: Into<String>>(
        mut self,
        caption: impl Into<String>,
        entries: impl IntoIterator<Item = (L, Icon, T)>,
    ) -> Self {
        let entries = entries
            .into_iter()
            .map(|(label, icon, value)| (label.into(), icon, value))
            .collect();
        self.sections.push(Section {
            caption: caption.into(),
            entries,
            notes: Vec::new(),
        });
        self
    }

    pub fn on_select(mut self, action: impl Fn(&mut S, T) + 'static) -> Self {
        self.action = Some(Rc::new(action));
        self
    }

    /// 在一项上按中键（在新标签里开）。
    pub fn on_middle_press(mut self, action: impl Fn(&mut S, T) + 'static) -> Self {
        self.middle = Some(Rc::new(action));
        self
    }

    /// 在一项上按右键弹出的菜单（推出设备、从收藏里拿掉）：`items` 在打开时才调，给的是对着的那一项。
    pub fn menu(mut self, items: impl Fn(&S, &T) -> Vec<MenuItem<S>> + 'static) -> Self {
        self.menu = Some(Rc::new(items));
        self
    }

    /// 文件能放进哪几项（文件夹、回收站）：拖着文件停在 `takes` 说放得进的那一项上它亮起来，放下了交给 `on_drop`
    /// （那一项、`file://` 地址、谁拖来的）。
    pub fn drop_into(
        mut self,
        takes: impl Fn(&S, &T, DragOrigin) -> bool + 'static,
        on_drop: impl Fn(&mut S, &T, Vec<String>, DragOrigin) + 'static,
    ) -> Self {
        self.drops = Some((Rc::new(takes), Rc::new(on_drop)));
        self
    }

    /// 刚加的这一组的缝里放得进拖来的东西，插成新的一项（文件夹拖进收藏）：拖着 `takes` 说要的东西时，项的上下边、
    /// 小标题、组下面的空白算缝，停在上面亮一道线，放下了交给 `on_insert`（插在第几个、`file://` 地址、谁拖来的）；
    /// 项的中间照旧是放进那一项。这组空着时平时不画，拖着要的东西进了窗口才露出小标题。
    pub fn inserts(
        mut self,
        takes: impl Fn(&S, DragOrigin) -> bool + 'static,
        on_insert: impl Fn(&mut S, usize, Vec<String>, DragOrigin) + 'static,
    ) -> Self {
        self.inserts = Some(Inserts {
            section: self
                .sections
                .len()
                .checked_sub(1)
                .expect("先加组，再说它能插"),
            takes: Rc::new(takes),
            on_insert: Rc::new(on_insert),
        });
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    /// 开着的右键菜单。
    fn menu_panel(&self, app: &S) -> Option<Element<S>> {
        let (value, (x, y)) = self.menu_open.as_ref()?;
        let items = (self.menu.as_ref()?)(app, value);
        let anchor = Anchor {
            area: Some((*x, *y, 0.0, 0.0)),
            side: PopupSide::Below,
        };
        Some(menu_panel(items, anchor, false).key(self.menus_opened))
    }

    /// 逻辑像素的高度 `y` 上是哪一项。
    fn entry_at(&self, y: f32) -> Option<&T> {
        let rows = self.tops().rows;
        rows.iter()
            .zip(self.entries())
            .find(|(top, _)| (**top..**top + ROW_HEIGHT).contains(&y))
            .map(|(_, (_, _, value))| value)
    }

    fn entries(&self) -> impl Iterator<Item = &(String, Icon, T)> {
        self.sections.iter().flat_map(|section| &section.entries)
    }

    /// 能插的那组空着、没有拖着能插的东西进来：整组不画。
    fn hidden(&self, section: usize) -> bool {
        !self.revealed
            && self.sections[section].entries.is_empty()
            && self
                .inserts
                .as_ref()
                .is_some_and(|inserts| inserts.section == section)
    }

    /// 第 `section` 组的项在所有项里是第几到第几个。
    fn rows_of(&self, section: usize) -> std::ops::Range<usize> {
        let first = self.sections[..section]
            .iter()
            .map(|section| section.entries.len())
            .sum();
        first..first + self.sections[section].entries.len()
    }

    /// 每个小标题、每项、每行灰字的顶边（逻辑像素），以及总高。不画的组小标题在那里，不占地方。
    fn tops(&self) -> Tops {
        let (mut captions, mut rows, mut notes) = (Vec::new(), Vec::new(), Vec::new());
        let mut y = TOP;
        for (index, section) in self.sections.iter().enumerate() {
            captions.push(y);
            if self.hidden(index) {
                continue;
            }
            y += match (section.caption.is_empty(), index) {
                (false, _) => CAPTION_HEIGHT,
                (true, 0) => 0.0,
                (true, _) => QUIET_GAP,
            };
            for _ in &section.entries {
                rows.push(y);
                y += ROW_HEIGHT + ROW_GAP;
            }
            for _ in &section.notes {
                notes.push(y);
                y += ROW_HEIGHT + ROW_GAP;
            }
            y += GROUP_GAP;
        }
        Tops {
            captions,
            rows,
            notes,
            height: y,
        }
    }

    /// 选中块现在的上下边（物理像素），按上次排版的缩放。
    fn pill_pixels(&self) -> (i32, i32) {
        let row = f64::from(ROW_HEIGHT * self.scale);
        let (top, bottom) = self.pill.edges();
        ((top * row).round() as i32, (bottom * row).round() as i32)
    }

    fn selected_top(&self) -> Option<f32> {
        let index = self
            .entries()
            .position(|(_, _, value)| *value == self.selected)?;
        Some(self.tops().rows[index])
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Widget<S> for Nav<S, T> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        Some(Node::new(Role::ListBox))
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Nav<S, T> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        let moved = self.selected != incoming.selected;
        self.sections = incoming.sections;
        self.selected = incoming.selected;
        self.action = incoming.action;
        self.middle = incoming.middle;
        self.menu = incoming.menu;
        self.drops = incoming.drops;
        self.inserts = incoming.inserts;
        self.actions = incoming.actions;
        self.frame = incoming.frame;
        if let (true, Some(top)) = (moved, self.selected_top()) {
            let top = f64::from(top / ROW_HEIGHT);
            self.pill.move_to(top, top + 1.0);
            change |= Change::ANIMATE;
        }
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let mut children = vec![Element::new(NavPill)];
        children.extend(self.sections.iter().map(|section| {
            Element::from(
                text(section.caption.as_str())
                    .size(TextSize::Caption)
                    .weight(FontWeight::Medium)
                    .tone(Tone::Muted),
            )
        }));
        let keys_moved = std::mem::take(&mut self.keys_moved);
        let in_sections = self
            .sections
            .iter()
            .enumerate()
            .flat_map(|(index, section)| section.entries.iter().map(move |entry| (index, entry)));
        children.extend(in_sections.map(|(section, (label, icon, value))| {
            Element::new(NavItem {
                label: label.clone(),
                icon: icon.clone(),
                selected: *value == self.selected,
                takes_focus: keys_moved && *value == self.selected,
                choose: self.action.clone().map(|action| {
                    let value = value.clone();
                    Rc::new(move |app: &mut S| action(app, value.clone())) as ChooseAction<S>
                }),
                drop: self.drops.clone().map(|(takes, on_drop)| ItemDrop {
                    takes: {
                        let value = value.clone();
                        Rc::new(move |app: &S, origin| takes(app, &value, origin))
                    },
                    on_drop: {
                        let value = value.clone();
                        Rc::new(move |app: &mut S, uris, origin| on_drop(app, &value, uris, origin))
                    },
                }),
                edges: self
                    .inserts
                    .as_ref()
                    .filter(|inserts| inserts.section == section)
                    .map(|inserts| Rc::clone(&inserts.takes)),
                dropping: Spring::new(0.0, SpringParams::FADE),
                drop_shown: 0,
                shaped: None,
            })
        }));
        children.extend(self.extra_children());
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        self.scale = scale;
        self.revealed = match (cx.incoming_drag(), &self.inserts) {
            (Some(origin), Some(inserts)) => (inserts.takes)(cx.app(), origin),
            _ => false,
        };
        let tops = self.tops();
        let (caption_tops, row_tops) = (&tops.captions, &tops.rows);
        let own = constraints.fit(
            self.frame,
            Extent::new(cx.px(212.0), tops.height * scale),
            scale,
        );
        let children = cx.children();
        let (pill, rest) = (children[0], &children[1..]);
        let (captions, rest) = rest.split_at(self.sections.len());
        let (items, extras) = rest.split_at(row_tops.len());
        for (index, (caption, top)) in captions.iter().zip(caption_tops).enumerate() {
            if self.hidden(index) {
                cx.measure(*caption, Constraints::tight(0.0, 0.0));
                cx.place(*caption, 0.0, 0.0);
                continue;
            }
            let size = cx.measure(*caption, Constraints::new(own.width, cx.px(CAPTION_HEIGHT)));
            let y = top * scale + (cx.px(CAPTION_HEIGHT) - size.height) / 2.0;
            cx.place(*caption, cx.px(INSET), y.round());
        }
        let row = Constraints::tight(own.width, cx.px(ROW_HEIGHT).round());
        for (item, top) in items.iter().zip(row_tops) {
            cx.measure(*item, row);
            cx.place(*item, 0.0, (top * scale).round());
        }
        self.place_extras(cx, extras, &tops, own.width);
        if !self.pill_placed {
            if let Some(top) = self.selected_top() {
                let top = f64::from(top / ROW_HEIGHT);
                self.pill.jump_to(top, top + 1.0);
                self.pill_placed = true;
            }
        }
        self.placed_pill = self.pill_pixels();
        let (top, bottom) = self.placed_pill;
        let pill_size = if self.selected_top().is_some() {
            Constraints::tight(own.width, (bottom - top) as f32)
        } else {
            Constraints::tight(0.0, 0.0)
        };
        cx.measure(pill, pill_size);
        cx.place(pill, 0.0, top as f32);
        let panel = self.menu_panel(cx.app());
        cx.set_float(panel);
        own
    }

    /// 选中的那项拿着焦点时：上下键选上一项、下一项，Home、End 选头尾。到头了不动，也不往上交（不滚页面）。
    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                y,
                button: PointerButton::Middle,
                ..
            } => {
                let y = (y - f64::from(cx.bounds().y)) as f32 / cx.scale();
                let (Some(middle), Some(value)) = (self.middle.clone(), self.entry_at(y).cloned())
                else {
                    return Status::Ignored;
                };
                cx.update(move |app| middle(app, value));
                return Status::Handled;
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Secondary,
            } if self.menu.is_some() => {
                let (bounds, scale) = (cx.bounds(), cx.scale());
                let at = (
                    (x - f64::from(bounds.x)) as f32 / scale,
                    (y - f64::from(bounds.y)) as f32 / scale,
                );
                let Some(value) = self.entry_at(at.1).cloned() else {
                    return Status::Ignored;
                };
                self.menus_opened += 1;
                self.menu_open = Some((value, at));
                cx.invalidate(Change::LAYOUT);
                return Status::Handled;
            }
            Event::Dismiss => {
                self.menu_open = None;
                cx.invalidate(Change::LAYOUT);
                return Status::Handled;
            }
            // 项没接的（小标题、缝、空白、放不进的项）到这里：停在能插的那组的缝上就接。
            Event::DragOver {
                y, offered, origin, ..
            } if offered.files => {
                let gap = self.gap_at(cx, y, origin);
                self.show_gap(gap, cx);
                if gap.is_none() {
                    return Status::Ignored;
                }
                cx.accept_drop(FILES);
                return Status::Handled;
            }
            Event::DragLeft => {
                self.show_gap(None, cx);
                return Status::Ignored;
            }
            Event::Drop {
                y,
                transfer: Transfer::Files(ref uris),
                origin,
                ..
            } => {
                let gap = self.gap_at(cx, y, origin);
                self.show_gap(None, cx);
                let Some(gap) = gap else {
                    return Status::Ignored;
                };
                let on_insert = Rc::clone(&self.inserts.as_ref().expect("有缝才插").on_insert);
                let uris = uris.clone();
                cx.update(move |app| on_insert(app, gap, uris, origin));
                return Status::Handled;
            }
            _ => {}
        }
        let (Event::Key(input), Some(action)) = (event, self.action.clone()) else {
            return Status::Ignored;
        };
        let values: Vec<T> = self.entries().map(|(_, _, value)| value.clone()).collect();
        let Some(current) = values.iter().position(|value| *value == self.selected) else {
            return Status::Ignored;
        };
        let next = match input.key {
            Key::Up => current.saturating_sub(1),
            Key::Down => (current + 1).min(values.len() - 1),
            Key::Home => 0,
            Key::End => values.len() - 1,
            _ => return Status::Ignored,
        };
        if next != current {
            self.keys_moved = true;
            let value = values[next].clone();
            cx.update(|app| action(app, value));
        }
        Status::Handled
    }

    /// 拖着停在缝上：那里一道强调色的线，两头和项里的图标、右边留的一样宽。
    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(gap) = self.gap else {
            return;
        };
        let thickness = cx.px(LINE).round();
        let y = cx.bounds.y as f32 + cx.px(self.gap_line(gap)) - thickness / 2.0;
        let inset = cx.px(INSET).round() as i32;
        let line = Rect::new(
            cx.bounds.x + inset,
            y.round() as i32,
            cx.bounds.width - 2 * inset,
            thickness as i32,
        );
        painter.fill_rounded_rect(line, thickness / 2.0, cx.theme.palette.accent);
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pill.step(seconds);
        // 选中块在排版时摆：走到了新的像素才要重排。
        let moved = self.pill_pixels() != self.placed_pill;
        Animation {
            change: if moved { Change::LAYOUT } else { Change::NONE },
            running: !self.pill.is_settled(),
            ..Animation::IDLE
        }
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> From<Nav<S, T>> for Element<S> {
    fn from(nav: Nav<S, T>) -> Self {
        Element::new(nav)
    }
}

/// 垫在选中项底下的淡底。位置由导航定。
struct NavPill;

impl<S: 'static> Widget<S> for NavPill {
    fn merge(&mut self, _newer: Box<dyn Widget<S>>) -> Change {
        Change::NONE
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        painter.fill_rounded_rect(
            cx.bounds,
            cx.px(cx.theme.radius.control),
            cx.theme.palette.accent_soft,
        );
    }
}

/// 导航里的一项：图标加名字，选中时换强调色（底色是导航垫在底下的选中块、窗口那一块悬停底）。
struct NavItem<S: 'static> {
    label: String,
    icon: Icon,
    selected: bool,
    /// 方向键选到了这一项：接过焦点。
    takes_focus: bool,
    choose: Option<ChooseAction<S>>,
    drop: Option<ItemDrop<S>>,
    /// 在能插的那组里：拖着这个说要的东西时，上下边是缝（交给导航插一项），不是放进这一项。
    edges: Option<ItemTakes<S>>,
    /// 拖着文件停在这一项上、放得进去：放得进的样子淡入淡出；画出来的浓淡（按 4096 取整）。
    dropping: Spring,
    drop_shown: i32,
    shaped: Option<(f32, TextLine)>,
}

/// 这一项接不接放进来的文件、放下了做什么。
struct ItemDrop<S> {
    takes: ItemTakes<S>,
    on_drop: ItemDropAction<S>,
}

impl<S: 'static> NavItem<S> {
    /// 拖着的文件停在上面放不放得进来。
    fn takes(&self, cx: &EventCx<'_, S>, origin: DragOrigin) -> bool {
        self.drop
            .as_ref()
            .is_some_and(|drop| (drop.takes)(cx.app(), origin))
    }

    /// 拖着的停在 `y`（窗口坐标）是在上下边的缝里，交给导航插一项。
    fn on_edge(&self, cx: &EventCx<'_, S>, y: f64, origin: DragOrigin) -> bool {
        let bounds = cx.bounds();
        let edge = f64::from(INSERT_EDGE * cx.scale());
        let in_band = y < f64::from(bounds.y) + edge || y >= f64::from(bounds.bottom()) - edge;
        in_band
            && self
                .edges
                .as_ref()
                .is_some_and(|takes| takes(cx.app(), origin))
    }

    /// 放得进的样子淡入（`true`）、淡出。
    fn light(&mut self, lit: bool, cx: &mut EventCx<'_, S>) {
        self.dropping.set_target(f64::from(u8::from(lit)));
        cx.invalidate(Change::ANIMATE);
    }
}

impl<S: 'static> Widget<S> for NavItem<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::ListBoxOption);
        node.set_label(self.label.as_str());
        node.set_selected(self.selected);
        if self.choose.is_some() {
            node.add_action(Action::Click);
        }
        Some(node)
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: NavItem<S> = newer(newer_widget);
        let mut change = Change::paint_if(
            &(&self.icon, self.selected),
            &(&incoming.icon, incoming.selected),
        );
        if self.label != incoming.label {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        if incoming.takes_focus {
            change |= Change::FOCUS;
        }
        self.label = incoming.label;
        self.icon = incoming.icon;
        self.selected = incoming.selected;
        self.choose = incoming.choose;
        self.drop = incoming.drop;
        self.edges = incoming.edges;
        change
    }

    /// Tab 只停在选中的那一项上：一组只占一个位置，项和项之间用上下键走。
    fn focusable(&self) -> bool {
        self.selected && self.choose.is_some()
    }

    /// 能选的项悬停时垫满整项。
    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.choose
            .as_ref()
            .map(|_| Spot::filling(bounds, theme.radius.control, scale))
    }

    fn glow_parking(&self) -> Parking {
        match self.selected {
            true => Parking::Chosen,
            false => Parking::Sidebar,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.body);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            self.shaped = Some((size, cx.text().line(&self.label, size, FontWeight::Medium)));
        }
        constraints.min
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.dropping.step(seconds);
        let shown = quantize(self.dropping.value());
        let change = Change::paint_if(&self.drop_shown, &shown);
        self.drop_shown = shown;
        Animation {
            change,
            running: !self.dropping.is_settled(),
            ..Animation::IDLE
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.drop_shown > 0 {
            let alpha = self.dropping.value() as f32;
            let radius = cx.px(cx.theme.radius.control);
            paint_drop_target(painter, cx, cx.bounds, radius, alpha);
        }
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let icon = cx.px(ICON).round() as i32;
        let frame = Rect::new(
            bounds.x + cx.px(INSET).round() as i32,
            bounds.y + (bounds.height - icon) / 2,
            icon,
            icon,
        );
        draw_icon(
            painter,
            &self.icon,
            frame,
            if self.selected {
                palette.accent
            } else {
                palette.muted
            },
        );
        if let Some((_, line)) = &self.shaped {
            let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
            let x = frame.right() + cx.px(ICON_GAP).round() as i32;
            // 放不下时末尾省略（Finder 的侧栏也这样），不让字被项的边切掉半个。
            let room = bounds.right() - cx.px(INSET).round() as i32 - x;
            line.draw_fitted(
                painter,
                cx.text,
                x,
                y,
                room,
                if self.selected {
                    palette.on_accent_soft
                } else {
                    palette.text
                },
            );
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            }
            | Event::Activate(Pressed::Itself) => {
                if let (Some(choose), false) = (self.choose.clone(), self.selected) {
                    cx.update(|app| choose(app));
                }
                Status::Handled
            }
            Event::DragOver {
                y, offered, origin, ..
            } if offered.files && self.takes(cx, origin) && !self.on_edge(cx, y, origin) => {
                cx.accept_drop(FILES);
                self.light(true, cx);
                Status::Handled
            }
            Event::DragLeft => {
                self.light(false, cx);
                Status::Ignored
            }
            Event::Drop {
                y,
                transfer: Transfer::Files(ref uris),
                origin,
                ..
            } if self.takes(cx, origin) && !self.on_edge(cx, y, origin) => {
                self.light(false, cx);
                let on_drop = Rc::clone(&self.drop.as_ref().expect("放得进才接").on_drop);
                let uris = uris.clone();
                cx.update(move |app| on_drop(app, uris, origin));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}
