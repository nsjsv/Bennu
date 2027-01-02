//! 列表、网格怎么选：点只选它；Ctrl 点切换它；Shift 点从连选起点
//! 连到它，Ctrl+Shift 点把这段加上；按在已经选中的一个上先不动（好拖走好几个），松开时没拖才只选它；
//! 按在空白处清空（本来就没选也交一次），拖开就拉框（[`super::marquee`]）；右键不算选，菜单对着哪几项另外交
//! （[`List::on_menu_target`]）。

use std::ops::Range;
use std::rc::Rc;

use tondo::{Painter, PointerButton, Rect, Transfer};

use super::again::Again;
use super::marquee::Marquee;
use super::List;
use crate::selection::Selection;
use crate::widget::{Change, Event, EventCx, PaintCx, Status};
use crate::widgets::appear::{Appear, Appearance};

/// 按下以后挪出这么远（逻辑像素）才算开始拖，手抖一下不算。
pub(super) const DRAG_THRESHOLD: f64 = 6.0;
/// 右键菜单对着、又没选中的那一项围的那圈边多宽（逻辑像素）。
const MENU_RING: f32 = 1.5;

pub(super) type SelectAction<S> = Rc<dyn Fn(&mut S, Selection)>;
pub(super) type ActivateAction<S> = Rc<dyn Fn(&mut S, usize)>;
pub(super) type SettledAction<S> = Rc<dyn Fn(&mut S, Settled)>;
pub(super) type BlankAction<S> = Rc<dyn Fn(&mut S)>;
pub(super) type DragPayload<S> = Rc<dyn Fn(&mut S, &Selection) -> Transfer>;

/// 选中是怎么定下来的（[`List::on_settled`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// 点了一下。
    Clicked,
    /// 方向键挪过去的：还可能接着挪。
    Stepped,
}

/// 按下以后、松开之前这一下在干什么。
pub(super) enum Gesture {
    /// 按在第 `index` 个上，按在 `at`：挪远了把选中的拖走。`narrow`：它原来就在选中的几个里、
    /// 没按 Ctrl/Shift，松开时没拖就只选它。`settles`：松开时没拖就定下来（[`List::on_settled`]）。
    Item {
        index: usize,
        at: (f64, f64),
        narrow: bool,
        settles: bool,
    },
    /// 按在空白处，按在 `at`；`base` 是拉框时要留下的（按着 Ctrl 或 Shift 时原来选的）。
    Blank {
        at: (f64, f64),
        base: Selection,
        settles: bool,
    },
    /// 在拉框。
    Marquee(Marquee),
}

impl Gesture {
    /// 条目换了格（[`List::reweave`]）。
    pub(super) fn renumber(&mut self, moved: impl Fn(usize) -> usize) {
        if let Self::Item { index, .. } = self {
            *index = moved(*index);
        }
    }
}

/// 右键菜单对着的几项外面那一圈边：菜单出来时淡入，收了在原处淡掉。
pub(super) struct MenuRing {
    around: Selection,
    shown: Appear,
    painted: Appearance,
}

impl MenuRing {
    pub(super) fn around(around: Selection) -> Self {
        let mut shown = Appear::hidden();
        if !around.is_empty() {
            shown.come();
        }
        Self {
            around,
            shown,
            painted: Appearance::HIDDEN,
        }
    }

    pub(super) fn merge(&mut self, incoming: Self) -> Change {
        if incoming.around.is_empty() {
            self.shown.leave();
        } else if self.around != incoming.around || self.painted == Appearance::HIDDEN {
            *self = incoming;
        } else {
            self.shown.come();
        }
        match self.is_settled() {
            true => Change::NONE,
            false => Change::ANIMATE,
        }
    }

    /// 推一步，返回看不看得出变了。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        self.shown.step(seconds);
        let look = self.shown.look();
        let changed = look != self.painted;
        self.painted = look;
        changed
    }

    pub(super) fn is_settled(&self) -> bool {
        self.shown.is_settled()
    }
}

impl<S: 'static> List<S> {
    /// 这几段（从小到大）只给人看，不是能挑的东西（空文件夹下面那句「没有项目」、还在传进来的文件）：
    /// 不能选，方向键跳过，点上去和点空白一样，拉框、全选都不带上。
    pub fn inert(mut self, items: impl Into<Rc<[Range<usize>]>>) -> Self {
        self.inert_items = items.into();
        self.inert = Rc::clone(&self.inert_items);
        self
    }

    /// 点、Ctrl 点、Shift 点、框选、方向键改了选中时做什么：应用存下来，下次描述用 `.selection` 带回来。
    /// 不给就是不能选，点击照常交给行里的内容。
    pub fn on_select(mut self, action: impl Fn(&mut S, Selection) + 'static) -> Self {
        self.on_select = Some(Rc::new(action));
        self
    }

    /// 选中定下来了做什么：点了一下松开、没拖没拉框（点空白处也算），或者方向键挪过去的。选中了就打开的列表（分栏）在这里
    /// 打开：按下那一刻还不知道是不是要拖走它。按着 Ctrl、Shift 选好几个不算。
    pub fn on_settled(mut self, action: impl Fn(&mut S, Settled) + 'static) -> Self {
        self.on_settled = Some(Rc::new(action));
        self
    }

    /// 右键按下时菜单对着的那几项：按在选中的一个上是选中的全部，按在别的一项上是它一个，按在空白处是空的。
    /// 每按一次都交，菜单本身由外面包着的右键菜单出。和 [`List::on_select`] 分开：选中了就打开的列表（分栏、
    /// 文件夹树）右键不能打开。不给就不理右键。
    pub fn on_menu_target(mut self, action: impl Fn(&mut S, Selection) + 'static) -> Self {
        self.on_menu_target = Some(Rc::new(action));
        self
    }

    /// 右键菜单正对着这几项，它们没有选中：各围一圈边。右键不是点，选中的那几个照样亮着。
    pub fn menu_on(mut self, items: Selection) -> Self {
        self.menu_ring = MenuRing::around(items);
        self
    }

    pub(super) fn paint_menu_ring(&self, painter: &mut Painter, cx: &PaintCx<'_>) {
        let ((unit_x, unit_y), scale) = (self.glow_unit(), f64::from(self.scroller.scale()));
        let (beside, above) = self.glow_gap();
        let (beside, above) = (cx.px(beside).round() as i32, cx.px(above).round() as i32);
        let left = self.start_beside() as i32;
        let top = self.pinned - self.scroller.pixel_offset() as i32;
        let ink = cx.theme.palette.accent;
        let ink = ink.with_alpha(ink.a * self.menu_ring.painted.opacity());
        let ringed = self.menu_ring.around.iter();
        for item in ringed.filter(|item| self.items.contains(item)) {
            let (y, _, column) = self.lines.place(item);
            let (x, y) = (column as f64 * unit_x, y * scale);
            let rect = Rect::from_edges(
                left + x.round() as i32 + beside,
                top + y.round() as i32 + above,
                left + (x + unit_x).round() as i32 - beside,
                top + (y + unit_y).round() as i32 - above,
            );
            let rect = self.course.turn_rect(rect);
            let rect = rect.translate(cx.bounds.x, cx.bounds.y);
            let (radius, width) = (cx.px(cx.theme.radius.row), cx.px(MENU_RING).round());
            painter.stroke_rounded_rect(rect, radius, width, ink);
        }
    }

    /// 在空白处双击时做什么：第一下已经照常清空了选中，第二下只做这个，不再清空、拉框。
    pub fn on_blank_double_click(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_blank_double_click = Some(Rc::new(action));
        self
    }

    pub(super) fn is_inert(&self, index: usize) -> bool {
        self.inert_run(index).is_some()
    }

    /// 第 `index` 项只给人看时它所在的那一段。
    pub(super) fn inert_run(&self, index: usize) -> Option<&Range<usize>> {
        let run = self.inert.partition_point(|run| run.end <= index);
        self.inert.get(run).filter(|run| run.contains(&index))
    }

    /// 选择相关的指针事件；不能选的列表（没给 `on_select`）都不管。
    pub(super) fn select_event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if self.on_select.is_none() {
            return Status::Ignored;
        }
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                self.press(x, y, cx);
                Status::Handled
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Secondary,
            } => {
                if let Some(action) = self.on_menu_target.clone() {
                    let target = match self.hit(cx, x, y) {
                        Some(index) if self.selection.contains(index) => {
                            self.selection.focused_on(index)
                        }
                        Some(index) => Selection::only(index),
                        None => Selection::default(),
                    };
                    let target = self.weave.selection_in_items(&target);
                    cx.update(|app| action(app, target));
                }
                Status::Ignored
            }
            Event::PointerMoved { x, y } if self.gesture.is_some() => {
                self.pointer_moved(x, y, cx);
                Status::Handled
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } if self.gesture.is_some() => {
                match self.gesture.take().expect("刚看过") {
                    Gesture::Item {
                        index,
                        narrow,
                        settles,
                        ..
                    } => {
                        if narrow {
                            self.select(cx, Selection::only(index));
                        }
                        if settles {
                            self.settle(cx, Settled::Clicked);
                        }
                    }
                    Gesture::Blank { settles: true, .. } => self.settle(cx, Settled::Clicked),
                    Gesture::Blank { .. } => {}
                    Gesture::Marquee(_) => self.end_marquee(cx),
                }
                Status::Handled
            }
            Event::Key(ref input) => self.key_pressed(input, cx),
            Event::Wake => {
                if let Some(Gesture::Marquee(mut marquee)) = self.gesture.take() {
                    self.scroll_marquee(&mut marquee, cx);
                    self.gesture = Some(Gesture::Marquee(marquee));
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn press(&mut self, x: f64, y: f64, cx: &mut EventCx<'_, S>) {
        cx.capture_pointer();
        cx.request_focus();
        let clicks = self.clicks.press(cx, x, y);
        let modifiers = cx.modifiers();
        let choosing_many = modifiers.ctrl || modifiers.shift;
        let pressed = self.hit(cx, x, y);
        self.again = Again::Idle;
        let double = clicks == 2 && !choosing_many && self.last_press == Some(pressed);
        self.last_press = (!choosing_many).then_some(pressed);
        let Some(index) = pressed else {
            if let (true, Some(action)) = (double, self.on_blank_double_click.clone()) {
                cx.update(|app| action(app));
                return;
            }
            let base = if choosing_many {
                self.selection.clone()
            } else {
                // 自己没选着什么也交：别的列表里可能选着（分栏里的另一栏），点这里一样是清空。
                self.give_selection(cx, Selection::default());
                Selection::default()
            };
            self.gesture = Some(Gesture::Blank {
                at: (x, y),
                base,
                settles: !choosing_many,
            });
            return;
        };
        if clicks == 1 && !choosing_many {
            self.again = self.pressed_again(index, (x, y), cx);
        }
        let current = &self.selection;
        let narrow = !choosing_many && current.contains(index);
        let next = if modifiers.shift {
            let span = Selection::span(current.anchor().unwrap_or(index), index);
            if modifiers.ctrl {
                current.union(&span)
            } else {
                span
            }
        } else if modifiers.ctrl {
            current.toggled(index)
        } else if narrow {
            current.focused_on(index)
        } else {
            Selection::only(index)
        };
        self.select(cx, next);
        self.gesture = Some(Gesture::Item {
            index,
            at: (x, y),
            narrow: narrow && self.selection.len() > 1,
            settles: !choosing_many,
        });
        if let (true, Some(activate)) = (double, self.on_activate.clone()) {
            let item = self.item(index);
            cx.update(|app| activate(app, item));
        }
    }

    fn pointer_moved(&mut self, x: f64, y: f64, cx: &mut EventCx<'_, S>) {
        let reach = DRAG_THRESHOLD * f64::from(cx.scale());
        let moved_away = |at: (f64, f64)| (x - at.0).abs() > reach || (y - at.1).abs() > reach;
        let index = match self.gesture.take() {
            Some(Gesture::Marquee(mut marquee)) => {
                self.drag_marquee(&mut marquee, cx, (x, y));
                self.gesture = Some(Gesture::Marquee(marquee));
                return;
            }
            Some(Gesture::Blank { at, base, .. }) if moved_away(at) => {
                let mut marquee = self.start_marquee(cx, at, base);
                self.drag_marquee(&mut marquee, cx, (x, y));
                self.gesture = Some(Gesture::Marquee(marquee));
                return;
            }
            Some(Gesture::Item { index, at, .. }) if moved_away(at) => index,
            gesture => {
                self.gesture = gesture;
                return;
            }
        };
        // 挪开了：这一下不再是点，松开时也不收窄选中。
        self.again = Again::Idle;
        let (Some(payload), Some(cell)) = (self.payload.clone(), self.cell_node(cx, index)) else {
            return;
        };
        let dragged = self.weave.selection_in_items(&self.selection);
        let transfer = cx.update(|app| payload(app, &dragged));
        cx.start_drag_showing(cell, transfer);
    }

    /// 交给应用新的选中（去掉只给人看的那几项）；和现在的一样就不打扰它。列表自己不改，等应用在下一份
    /// 描述里带回来。
    pub(super) fn select(&self, cx: &mut EventCx<'_, S>, next: Selection) {
        let next = next.without(&self.inert);
        if next != self.selection {
            self.give_selection(cx, next);
        }
    }

    pub(super) fn settle(&self, cx: &mut EventCx<'_, S>, how: Settled) {
        if let Some(action) = self.on_settled.clone() {
            cx.update(|app| action(app, how));
        }
    }

    fn give_selection(&self, cx: &mut EventCx<'_, S>, next: Selection) {
        let on_select = self.on_select.clone().expect("能选的列表才走到这里");
        let next = self.weave.selection_in_items(&next);
        cx.update(|app| on_select(app, next));
    }

    /// 指针下面是第几个条目：落在格子里排了东西的那块才算，格子之间的空白、滚到列头底下的、只给人看的
    /// 那几项都不算（点上去和点空白一样）。
    pub(super) fn hit(&self, cx: &EventCx<'_, S>, x: f64, y: f64) -> Option<usize> {
        if self.above_items(cx, (x, y)) {
            return None;
        }
        let mut choosable = self.items.clone().filter(|&index| !self.is_inert(index));
        choosable.find(|&index| {
            let cell = self.cell_node(cx, index).expect("生成了的条目");
            let content = cx.tree.children(cell)[0];
            cx.tree.bounds(content).contains(x, y)
        })
    }

    /// 窗口里的点在内容里的哪儿（物理像素，原点是第一个条目的左上角）：按现在滚到的地方算，
    /// 自动滚时排版还没跟上也对。
    pub(super) fn to_content(&self, cx: &EventCx<'_, S>, at: (f64, f64)) -> (f64, f64) {
        let (x, y) = self.in_list(cx.bounds(), at);
        (
            x - self.start_beside() as f64,
            y - f64::from(self.pinned) + self.scroller.pixel_offset() as f64,
        )
    }

    /// 条目横着从哪儿起（物理像素，相对列表起点）：写组名的那一截后面，横着滚过去的往回退。
    pub(super) fn start_beside(&self) -> i64 {
        let across = self.table().map_or(0, |table| table.across.pixel_offset());
        i64::from(self.head) - across
    }

    /// 窗口里的点相对列表起点在哪（物理像素），按排的方向算（[`super::course`]）。
    pub(super) fn in_list(&self, bounds: Rect, (x, y): (f64, f64)) -> (f64, f64) {
        self.course
            .turn((x - f64::from(bounds.x), y - f64::from(bounds.y)))
    }

    /// 窗口里的点在条目前面空着的那一截上（列头）。
    pub(super) fn above_items(&self, cx: &EventCx<'_, S>, at: (f64, f64)) -> bool {
        self.in_list(cx.bounds(), at).1 < f64::from(self.pinned)
    }
}
