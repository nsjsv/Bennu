//! 导航列表（侧栏）：分组的小标题和带图标的项，选中块在项之间滑过去。小标题、每一项、选中块都是
//! 子控件：动的时候只重画动了的那几块。悬停底是窗口的（[`crate::glow`]）：侧栏那一块在项之间滑，停在
//! 指针最后经过的那一项上。拖着文件停在能放进去的一项上，那一项自己淡入放得进的样子；能插的那组（收藏）里
//! 停在两项中间的缝上，缝里亮一道线，放下插成新的一项。项和组能按住拖着换先后（[`arrange`]），标签还能拖成别的标签的
//! 下级（[`nest`]）。

use std::rc::Rc;

use tondo::accesskit::{Node, Role};
use tondo::{
    DragOrigin, Dropped, FontWeight, Key, Painter, PointerButton, PointerShape, PopupSide, Rect,
    Spring, SpringParams, TransferKinds,
};

use super::appear::Appear;
use super::chosen_block::BlockCard;
use super::icon::{icon, Icon};
use super::jelly::JellySpan;
use super::layout::row;
use super::menu::menu_panel;
use super::menu_item::MenuItem;
use super::pointer::with_pointer;
use super::press::hand;
use super::reorder::LiftCard;
use super::swap::swap;
use super::text::text;
use super::tooltip::tooltip;
use crate::element::{self, Element};
use crate::theme::{Corner, TextSize, Tone};
use crate::tree::NodeId;
use crate::units::{fill, Align, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Anchor, Animation, Change, Children, Event, EventCx, LayoutCx, Leaving,
    PaintCx, Status, Widget,
};

#[path = "nav_arrange.rs"]
mod arrange;
#[path = "nav_entry.rs"]
mod entry;
#[path = "nav_inserts.rs"]
mod inserts;
#[path = "nav_item.rs"]
mod item;
#[path = "nav_nest.rs"]
mod nest;
#[path = "nav_rows.rs"]
mod rows;

pub use entry::{nav_entry, NavEntry, NavMark, Presence};
use item::{ItemDrop, NavItem};
use nest::{LandingMark, Nests};
use rows::{Row, RowKind};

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
/// 下一层往里缩多少：看得出是下一层就行，侧栏窄，再多名字就被截了。
const LEVEL_INDENT: f32 = 16.0;
/// 点了能收起的小标题后面的箭头多大、离字多远。
const FOLD_ICON: f32 = 12.0;
const FOLD_GAP: f32 = 4.0;
/// 能插的那组里一项的上下这么宽算在缝里：放下是插一项，不是放进它。
const INSERT_EDGE: f32 = 8.0;
/// 缝里那道线多粗。
const LINE: f32 = 2.0;

struct Section<S: 'static, T> {
    caption: String,
    /// 点小标题收起、展开这一组（[`Nav::section_folds`]）。
    fold: Option<Fold<S>>,
    /// 小标题下面从上到下各是什么。
    rows: Vec<RowKind>,
    entries: Vec<NavEntry<S, T>>,
    /// 灰字、应用自己画的行，从上到下；交给树以后就空了。
    extras: Vec<Element<S>>,
}

struct Fold<S> {
    open: bool,
    on_toggle: ChooseAction<S>,
}

type SelectAction<S, T> = Rc<dyn Fn(&mut S, T)>;
type MenuItems<S, T> = Rc<dyn Fn(&S, &T) -> Vec<MenuItem<S>>>;
type ChooseAction<S> = Rc<dyn Fn(&mut S)>;
type Takes<S, T> = Rc<dyn Fn(&S, &T, DragOrigin) -> TransferKinds>;
type DropAction<S, T> = Rc<dyn Fn(&mut S, &T, Dropped, DragOrigin)>;
type ItemTakes<S> = Rc<dyn Fn(&S, DragOrigin) -> TransferKinds>;
type ItemDropAction<S> = Rc<dyn Fn(&mut S, Dropped, DragOrigin)>;
type InsertTakes<S> = Rc<dyn Fn(&S, DragOrigin) -> bool>;
type InsertAction<S> = Rc<dyn Fn(&mut S, usize, Dropped, DragOrigin)>;
type ArrangeAction<S, T> = Rc<dyn Fn(&mut S, usize, Vec<T>)>;
type ArrangeSections<S> = Rc<dyn Fn(&mut S, Vec<usize>)>;

/// 拖来的东西插进第 `section` 组的缝里（[`Nav::inserts`]）：插不插得进、插进第几个以后做什么。
struct Inserts<S> {
    section: usize,
    takes: InsertTakes<S>,
    on_insert: InsertAction<S>,
}

pub struct Nav<S: 'static, T: 'static> {
    sections: Vec<Section<S, T>>,
    selected: T,
    action: Option<SelectAction<S, T>>,
    middle: Option<SelectAction<S, T>>,
    menu: Option<MenuItems<S, T>>,
    /// 文件能放进哪几项（[`Nav::drop_into`]）。
    drops: Option<(Takes<S, T>, DropAction<S, T>)>,
    inserts: Option<Inserts<S>>,
    nests: Option<Nests<S, T>>,
    /// 放在第几组小标题右边的控件（[`Nav::section_action`]）；交给树以后只留组号。
    actions: Vec<(usize, Element<S>)>,
    action_sections: Vec<usize>,
    arrange: Option<ArrangeAction<S, T>>,
    arrange_sections: Option<ArrangeSections<S>>,
    /// 从上到下的每一行（不画的组也在里面），画在哪。
    rows: Vec<Row<T>>,
    /// 已经没了、正收起来淡掉的几行。
    gone: Vec<Row<T>>,
    /// 下一个多出来的行的 key。
    fresh: element::Key,
    /// 按住的那一行。
    grab: Option<arrange::Grab>,
    /// 浮起来的是第几行带着的那一块：拖着的，放下后落位、卡片淡掉的这一会儿还是它。
    carried: Option<usize>,
    /// 垫在它底下的卡片浮起来了几成。
    lift: Spring,
    /// 上次排版时拖着能插的东西进了窗口：能插的那组空着也露出小标题当落点。
    revealed: bool,
    /// 拖着停在能插的那组的哪道缝上：第几项的上边，项数是最后一项的下边。
    gap: Option<usize>,
    landing_mark: LandingMark,
    /// 开着右键菜单：对着哪一项、按在哪（逻辑像素，相对自己左上角）。
    menu_open: Option<(T, (f32, f32))>,
    /// 第几次打开：在别的项上再按右键是新的一块菜单。
    menus_opened: u32,
    frame: Frame,
    /// 选中块的上下边（按行高算，离导航顶几行）：走的时候拉长，到了晃一下。
    pill: JellySpan,
    /// 上次排版选中的那一行画在哪（逻辑像素）：它挪了选中块跟着挪。没有时直接放，不从顶上滑下来。
    pill_row: Option<f32>,
    /// 换了选中的项，选中块滑过去。
    pill_glides: bool,
    /// 选中块还剩几成：换到哪一项都不是的地方时在原处淡掉，再换到某一项时在那里淡入。
    pill_appear: Appear,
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
        nests: None,
        actions: Vec::new(),
        action_sections: Vec::new(),
        arrange: None,
        arrange_sections: None,
        rows: Vec::new(),
        gone: Vec::new(),
        fresh: 0,
        grab: None,
        carried: None,
        lift: Spring::new(0.0, SpringParams::FADE),
        revealed: false,
        gap: None,
        landing_mark: LandingMark::default(),
        menu_open: None,
        menus_opened: 0,
        frame: Frame {
            width: Length::Fixed(212.0),
            height: Length::Hug,
        },
        pill: JellySpan::new(0.0, 1.0),
        pill_row: None,
        pill_glides: false,
        pill_appear: Appear::shown(),
        scale: 1.0,
        keys_moved: false,
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 一组项，`caption` 是上面的小标题；空的不画小标题，只和上一组隔开一点。
    pub fn section(
        mut self,
        caption: impl Into<String>,
        entries: impl IntoIterator<Item = impl Into<NavEntry<S, T>>>,
    ) -> Self {
        self.sections.push(Section {
            caption: caption.into(),
            fold: None,
            rows: Vec::new(),
            entries: Vec::new(),
            extras: Vec::new(),
        });
        self.section_entries(entries)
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

    /// 东西能放进哪几项（文件夹、回收站）：`takes` 说这一项收哪几种，拖着的里面有要的，停在上面它就亮起来，放下了
    /// 交给 `on_drop`（那一项、内容或者没收成的原因、谁拖来的）。
    pub fn drop_into(
        mut self,
        takes: impl Fn(&S, &T, DragOrigin) -> TransferKinds + 'static,
        on_drop: impl Fn(&mut S, &T, Dropped, DragOrigin) + 'static,
    ) -> Self {
        self.drops = Some((Rc::new(takes), Rc::new(on_drop)));
        self
    }

    /// 刚加的这一组的缝里放得进拖来的文件，插成新的一项（文件夹拖进收藏）：拖着 `takes` 说要的文件时，项的上下边、
    /// 小标题、组下面的空白算缝，停在上面亮一道线，放下了交给 `on_insert`（插在第几个、内容或者没收成的原因、谁拖来的）；
    /// 项的中间照旧是放进那一项。这组空着时平时不画，拖着要的东西进了窗口才露出小标题。
    pub fn inserts(
        mut self,
        takes: impl Fn(&S, DragOrigin) -> bool + 'static,
        on_insert: impl Fn(&mut S, usize, Dropped, DragOrigin) + 'static,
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

    /// 窗口坐标 `y` 上是哪一项。
    fn entry_at(&self, cx: &EventCx<'_, S>, y: f64) -> Option<&T> {
        let row = self.row_at(self.inside(cx, y))?;
        self.entry(row).map(|entry| &entry.value)
    }

    fn entries(&self) -> impl Iterator<Item = &NavEntry<S, T>> {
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

    /// 选中块现在的上下边（物理像素），按上次排版的缩放。
    fn pill_pixels(&self) -> (i32, i32) {
        let row = f64::from(ROW_HEIGHT * self.scale);
        let (top, bottom) = self.pill.edges();
        ((top * row).round() as i32, (bottom * row).round() as i32)
    }

    /// 各行、选中块、卡片画到了哪个像素：排版时摆，走到了新的像素才要重排。
    fn placed(&self) -> impl Iterator<Item = i32> + '_ {
        let (top, bottom) = self.pill_pixels();
        let lift = (self.lift.value() * 255.0).round() as i32;
        let shade = |appear: &Appear| (appear.look().opacity() * 255.0) as i32;
        let look = move |row: &Row<T>| {
            let top = (row.shown() * self.scale).round() as i32;
            [top, shade(&row.appear)]
        };
        let rows = self.rows.iter().chain(&self.gone).flat_map(look);
        rows.chain([top, bottom, lift, shade(&self.pill_appear)])
    }

    /// 第 `section` 组的小标题；点了能收起、展开的后面跟一个箭头，整条都是手形。
    fn caption(&self, section: usize) -> Element<S> {
        let of_section = &self.sections[section];
        let caption = text(of_section.caption.as_str())
            .size(TextSize::Caption)
            .weight(FontWeight::Medium)
            .tone(Tone::Muted);
        let Some(fold) = &of_section.fold else {
            return caption.into();
        };
        let chevron = match fold.open {
            true => Icon::ChevronDown,
            false => Icon::ChevronRight,
        };
        let chevron = icon(chevron).size(FOLD_ICON).tone(Tone::Muted);
        let chevron = swap(Element::from(chevron).key(fold.open));
        let line = row(vec![caption.into(), chevron.into()])
            .gap(FOLD_GAP)
            .align(Align::Center)
            .width(fill())
            .height(fill());
        with_pointer(PointerShape::Pointer, line).into()
    }

    /// 第 `section` 组的 `entry` 的控件，`right` 是名字右边的控件、它左边的；有说明的外面包着悬停提示。
    fn item(&self, section: usize, entry: usize, right: [Option<Element<S>>; 2]) -> Element<S> {
        let of_section = &self.sections[section];
        let entry = &of_section.entries[entry];
        let value = &entry.value;
        let selected = *value == self.selected;
        let [trailing, aside] = right;
        let item = Element::new(NavItem {
            label: entry.label.clone(),
            mark: entry.mark.clone(),
            depth: entry.depth,
            presence: entry.presence,
            selected,
            picked: entry.picked,
            trailing,
            aside,
            takes_focus: self.keys_moved && selected,
            choose: self.action.clone().map(|action| {
                let value = value.clone();
                Rc::new(move |app: &mut S| action(app, value.clone())) as ChooseAction<S>
            }),
            draggable: self.arrange.is_some(),
            drop: self.drops.clone().map(|(takes, on_drop)| ItemDrop {
                takes: {
                    let value = value.clone();
                    Rc::new(move |app: &S, origin| takes(app, &value, origin))
                },
                on_drop: {
                    let value = value.clone();
                    Rc::new(move |app: &mut S, dropped, origin| {
                        on_drop(app, &value, dropped, origin)
                    })
                },
            }),
            edges: self
                .inserts
                .as_ref()
                .filter(|inserts| inserts.section == section)
                .map(|inserts| Rc::clone(&inserts.takes)),
            state: Default::default(),
        });
        match &entry.hint {
            Some(hint) => tooltip(item, hint.as_str()).into(),
            None => item,
        }
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Widget<S> for Nav<S, T> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        Some(Node::new(Role::ListBox))
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Nav<S, T> = newer(newer_widget);
        let moved = self.selected != incoming.selected;
        self.pill_glides |= moved;
        self.sections = incoming.sections;
        self.selected = incoming.selected;
        self.action = incoming.action;
        self.middle = incoming.middle;
        self.menu = incoming.menu;
        self.drops = incoming.drops;
        self.inserts = incoming.inserts;
        self.nests = incoming.nests;
        self.actions = incoming.actions;
        self.arrange = incoming.arrange;
        self.arrange_sections = incoming.arrange_sections;
        self.frame = incoming.frame;
        // 行可能多了少了、换了先后：按新的一份重排。
        Change::LAYOUT
    }

    /// 垫在拖着的那一块底下的卡片、选中块，然后从上到下每一行，最后是小标题右边的控件。
    fn children(&mut self, _app: &S) -> Children<S> {
        self.relist();
        let card = LiftCard {
            corner: Corner::Control,
        };
        let mut children = vec![
            Element::new(card),
            Element::new(BlockCard(Tone::AccentSoft)),
        ];
        let keys: Vec<element::Key> = self.rows.iter().map(|row| row.key).collect();
        for section in 0..self.sections.len() {
            children.push(self.caption(section));
            let of_section = &mut self.sections[section];
            let mut extras = std::mem::take(&mut of_section.extras).into_iter();
            for kind in of_section.rows.clone() {
                children.push(match kind {
                    RowKind::Entry(entry) => {
                        let of_entry = &mut self.sections[section].entries[entry];
                        let right = [of_entry.trailing.take(), of_entry.aside.take()];
                        self.item(section, entry, right)
                    }
                    RowKind::Caption | RowKind::Note | RowKind::Drawn => {
                        extras.next().expect("灰字、画的行各带着一个控件")
                    }
                });
            }
        }
        self.keys_moved = false;
        let actions = std::mem::take(&mut self.actions);
        self.action_sections = actions.iter().map(|(section, _)| *section).collect();
        for (row, key) in children[2..].iter_mut().zip(keys) {
            row.key = Some(key);
        }
        children.extend(actions.into_iter().map(|(_, action)| action));
        Children::Lingering {
            now: children,
            gone: self.gone.iter().map(|row| row.key).collect(),
        }
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn leave(&mut self) -> Leaving<S> {
        match self.menu_open.take() {
            Some(_) => Leaving::closing_menu(None),
            None => Leaving::nothing(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        self.scale = scale;
        self.revealed = match (cx.incoming_drag(), &self.inserts) {
            (Some(origin), Some(inserts)) => (inserts.takes)(cx.app(), origin),
            _ => false,
        };
        let dragged = self.dragged();
        let (tops, height) = match &dragged {
            Some(dragged) => self.tops(&dragged.order),
            None => self.tops(&self.described()),
        };
        self.aim_rows(&tops, |row| {
            let dragged = dragged
                .as_ref()
                .filter(|dragged| dragged.block.contains(&row))?;
            Some(dragged.top + tops[row] - tops[dragged.block.start])
        });
        let own = constraints.fit(self.frame, Extent::new(cx.px(212.0), height * scale), scale);
        let children = cx.children();
        let (card, pill, rest) = (children[0], children[1], &children[2..]);
        let (rows, rest) = rest.split_at(self.rows.len());
        let (actions, gone) = rest.split_at(self.action_sections.len());
        for (index, node) in rows.iter().enumerate() {
            self.place_row(cx, *node, index, own.width);
        }
        for (node, section) in actions.iter().zip(&self.action_sections) {
            self.place_action(cx, *node, *section, own.width);
        }
        self.place_gone(cx, gone);
        self.place_pill(cx, pill, own.width);
        self.lift.set_target(f64::from(u8::from(dragged.is_some())));
        if dragged.is_none() && self.lift.is_settled() {
            self.carried = None;
        }
        let block = self.carried.map(|row| self.block(row)).unwrap_or_default();
        self.place_card(cx, card, &block, own.width);
        // 卡片垫着谁谁就浮在上面，到卡片淡完：先放下的话卡片盖在它上面，指针也按到卡片上。
        for (index, node) in rows.iter().enumerate() {
            cx.lift(*node, block.contains(&index));
        }
        for (node, section) in actions.iter().zip(&self.action_sections) {
            let caption = block.start;
            let with_section = !block.is_empty()
                && self.rows[caption].kind == RowKind::Caption
                && self.rows[caption].section == *section;
            cx.lift(*node, with_section);
        }
        cx.lift(
            pill,
            self.selected_row().is_some_and(|row| block.contains(&row)),
        );
        // 让位、落位、选中块滑过去、卡片浮起是排版时才定下的，要说一声才有人推。
        if self.is_moving() {
            cx.animate();
        }
        let panel = self.menu_panel(cx.app());
        cx.set_float(panel);
        own
    }

    /// 按住、拖着一项时和指在它上面一样。
    fn pointer_shape(&self) -> PointerShape {
        hand(
            self.grab
                .as_ref()
                .is_some_and(|grab| self.entry(grab.row).is_some()),
        )
    }

    /// 选中的那项拿着焦点时：上下键选上一项、下一项，Home、End 选头尾。到头了不动，也不往上交（不滚页面）。
    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if let Some(status) = self.arrange_event(event, cx) {
            return status;
        }
        match *event {
            Event::PointerPressed {
                y,
                button: PointerButton::Middle,
                ..
            } => {
                let (Some(middle), Some(value)) =
                    (self.middle.clone(), self.entry_at(cx, y).cloned())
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
                let Some(value) = self.entry_at(cx, y).cloned() else {
                    return Status::Ignored;
                };
                // 这一项没有能做的事：不弹一块空的。
                let items = self.menu.clone().expect("刚看过有菜单");
                if items(cx.app(), &value).is_empty() {
                    return Status::Handled;
                }
                let (bounds, scale) = (cx.bounds(), cx.scale());
                let at = (
                    (x - f64::from(bounds.x)) as f32 / scale,
                    (y - f64::from(bounds.y)) as f32 / scale,
                );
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
                cx.accept_drop(TransferKinds::FILES);
                return Status::Handled;
            }
            Event::DragLeft => {
                self.show_gap(None, cx);
                return Status::Ignored;
            }
            Event::Drop {
                y,
                ref transfer,
                origin,
                ..
            } => {
                let gap = self.gap_at(cx, y, origin);
                self.show_gap(None, cx);
                let Some(gap) = gap else {
                    return Status::Ignored;
                };
                let on_insert = Rc::clone(&self.inserts.as_ref().expect("有缝才插").on_insert);
                let dropped = transfer.clone();
                cx.update(move |app| on_insert(app, gap, dropped, origin));
                return Status::Handled;
            }
            _ => {}
        }
        let (Event::Key(input), Some(action)) = (event, self.action.clone()) else {
            return Status::Ignored;
        };
        let values: Vec<T> = self.entries().map(|entry| entry.value.clone()).collect();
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
        self.paint_landing(painter, cx);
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
        let was_moving = self.is_moving();
        let before: Vec<i32> = self.placed().collect();
        let marked = self.landing_mark.look();
        self.landing_mark.step(seconds);
        self.pill.step(seconds);
        self.lift.step(seconds);
        self.pill_appear.step(seconds);
        for row in self.rows.iter_mut().chain(&mut self.gone) {
            row.top.step(seconds);
            row.appear.step(seconds);
        }
        // 停下的那一刻还要排一次，把浮起来的放回去。
        let stopped = was_moving && !self.is_moving();
        let moved = stopped || !self.placed().eq(before);
        let mut change = if moved { Change::LAYOUT } else { Change::NONE };
        // 缝里那道线、落在哪的那块底是自己画的。
        if moved && self.gap.is_some() || marked != self.landing_mark.look() {
            change |= Change::PAINT;
        }
        Animation {
            change,
            running: self.is_moving(),
            ..Animation::IDLE
        }
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    fn is_moving(&self) -> bool {
        let settled = |row: &Row<T>| row.top.is_settled() && row.appear.is_settled();
        !self.pill.is_settled()
            || !self.pill_appear.is_settled()
            || !self.lift.is_settled()
            || !self.landing_mark.is_settled()
            || !self.rows.iter().chain(&self.gone).all(settled)
    }

    /// 选中块垫在选中的那一行底下：换了选中的滑过去，那一行自己挪了就跟着挪；选中的不在这里了在原处淡掉。
    fn place_pill(&mut self, cx: &mut LayoutCx<'_, S>, pill: NodeId, width: f32) {
        if let Some(row) = self.selected_row() {
            let shown = self.rows[row].shown();
            let top = f64::from(shown / ROW_HEIGHT);
            match self.pill_row {
                None => self.pill.jump_to(top, top + 1.0),
                Some(_) if self.pill_glides => self.pill.move_to(top, top + 1.0),
                Some(before) => {
                    let moved = f64::from((shown - before) / ROW_HEIGHT);
                    self.pill.shift(moved, moved);
                }
            }
            self.pill_row = Some(shown);
            self.pill_appear.come();
        } else {
            self.pill_appear.leave();
            // 一开始就没有、已经淡完了：再有选中的时在那里淡入，不从老地方滑过去。
            if self.pill_row.is_none() || self.pill_appear.is_settled() {
                self.pill_row = None;
                self.pill_appear = Appear::hidden();
            }
        }
        self.pill_glides = false;
        let (top, bottom) = self.pill_pixels();
        cx.measure(pill, Constraints::tight(width, (bottom - top) as f32));
        cx.place(pill, 0.0, top as f32);
        cx.fade(pill, self.pill_appear.look().opacity());
    }

    /// 卡片垫在浮起来的那一块（`block`，空的是没有）底下，跟着它走，浮起、放下时淡入淡出。
    fn place_card(
        &self,
        cx: &mut LayoutCx<'_, S>,
        card: NodeId,
        block: &std::ops::Range<usize>,
        width: f32,
    ) {
        let (top, bottom) = match self.rows.get(block.clone()) {
            Some([first, .., last]) => (first.shown(), last.shown() + last.height()),
            Some([only]) => (only.shown(), only.shown() + only.height()),
            Some([]) | None => (0.0, 0.0),
        };
        let (top, bottom) = ((top * cx.scale()).round(), (bottom * cx.scale()).round());
        let width = if block.is_empty() { 0.0 } else { width };
        cx.measure(card, Constraints::tight(width, bottom - top));
        cx.place(card, 0.0, top);
        cx.lift(card, true);
        cx.fade(card, self.lift.value().clamp(0.0, 1.0) as f32);
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> From<Nav<S, T>> for Element<S> {
    fn from(nav: Nav<S, T>) -> Self {
        Element::new(nav)
    }
}
