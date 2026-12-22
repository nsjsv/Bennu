//! 能拖着换顺序的一排（标签条）：按下一个就选上它，按住横着拖开它浮起来跟着指针走，别的滑开让出位置；松手报从
//! 第几个挪到第几个，应用在回调里改顺序，下一份描述就是新顺序，各个从松手时画的地方滑到新位置。中键按在一个上
//! 单独报（关掉这个标签）。里面自己接按下的（关闭按钮）照常点，从那里拖不起来。各个多宽和一排（[`crate::row`]）
//! 一样分：按内容的按内容，占满的分剩下的；放不下时一起缩到 `.least(…)`，还放不下就横着滚（触控板横着滑、按着
//! Shift 转滚轮），选着的那个一直滚到看得见。滚轮上下转是换到前一个、后一个。

use std::rc::Rc;

use tondo::{accesskit, PointerButton, PointerShape, Rect, ScrollDelta};

use super::content::Content;
use super::press::hand;
use super::reorder::LiftCard;
use super::scroll::WHEEL_STEP;
use super::scroller::Scroller;
use super::slide::{Released, Slide};
use super::squeeze::allocate;
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::{Corner, Theme};
use crate::tree::NodeId;
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, Pressed,
    Status, Widget,
};

type IndexAction<S> = Rc<dyn Fn(&mut S, usize)>;
type PullAction<S> = Rc<dyn Fn(&mut S, usize, Pull)>;
type MoveAction<S> = Rc<dyn Fn(&mut S, usize, usize)>;

/// 离这一排的上下边这么远（逻辑像素）算拉了出去：横着排的时候手歪一点不算。
const PULL_DISTANCE: f64 = 16.0;

/// 按住的那个拉到了这一排外面。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    /// 指针在窗口的哪（逻辑像素）。
    At(f32, f32),
    /// 又拉回这一排：接着排顺序。
    Back,
    /// 在外面松了手；顺序没变。
    Dropped,
}

pub struct ReorderRow<S: 'static> {
    gap: f32,
    frame: Frame,
    on_select: Option<IndexAction<S>>,
    on_middle_press: Option<IndexAction<S>>,
    on_move: Option<MoveAction<S>>,
    on_pull: Option<PullAction<S>>,
    /// 正拉在外面的是第几个。
    pulled: Option<usize>,
    slide: Slide,
    /// 放不下时最窄缩到多宽（逻辑像素）。
    least: f32,
    selected: Option<usize>,
    across: Scroller,
    /// 上次滚到看得见的是第几个、一共几个、这一排多宽：哪样变了就再露出来一次，用户自己横着滚开的不动。
    revealed: Option<(usize, usize, i32)>,
    /// 滚轮上下转攒下的，满一格换一个。
    turned: f64,
}

/// `reorder_row(tabs)`：能拖着换顺序的一排，默认占满宽，间隔 `gap`（`.gap(…)` 改）。每个子控件给一个 key，
/// 换了顺序才认得出谁是谁。
pub fn reorder_row<S: 'static>(tabs: Vec<Element<S>>) -> ReorderRowElement<S> {
    ReorderRowElement {
        widget: ReorderRow {
            gap: 0.0,
            frame: Frame {
                width: fill(),
                height: Length::Hug,
            },
            on_select: None,
            on_middle_press: None,
            on_move: None,
            on_pull: None,
            pulled: None,
            slide: Slide::new(),
            least: 0.0,
            selected: None,
            across: Scroller::new(Axis::Horizontal),
            revealed: None,
            turned: 0.0,
        },
        tabs,
    }
}

/// 还没交给树的 [`ReorderRow`] 和它的各个。
pub struct ReorderRowElement<S: 'static> {
    widget: ReorderRow<S>,
    tabs: Vec<Element<S>>,
}

impl<S: 'static> ReorderRowElement<S> {
    pub fn gap(mut self, logical: f32) -> Self {
        self.widget.gap = logical;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.widget.frame.width = width.into();
        self
    }

    /// 放不下时各个最窄缩到多宽（本来就窄的不动），缩到底还放不下就横着滚。
    pub fn least(mut self, logical: f32) -> Self {
        self.widget.least = logical;
        self
    }

    /// 选着第几个：滚到看得见，滚轮上下转从它换到前一个、后一个。
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.widget.selected = index;
        self
    }

    /// 按下第几个（不等松开，也不等拖没拖），或者键盘焦点在它上面按了空格、回车。
    pub fn on_select(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.widget.on_select = Some(Rc::new(action));
        self
    }

    /// 中键按在第几个上：不算选上它。
    pub fn on_middle_press(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.widget.on_middle_press = Some(Rc::new(action));
        self
    }

    /// 拖完松手时：第 `from` 个挪到了第 `to` 个位置（`to` 是挪好以后的序号）。应用在这里改顺序。
    pub fn on_move(mut self, action: impl Fn(&mut S, usize, usize) + 'static) -> Self {
        self.widget.on_move = Some(Rc::new(action));
        self
    }

    /// 按住第几个往上、往下拉出了这一排：指针每挪一下、拉回来、松手都报（标签拉到窗格边上分屏）。
    pub fn on_pull(mut self, action: impl Fn(&mut S, usize, Pull) + 'static) -> Self {
        self.widget.on_pull = Some(Rc::new(action));
        self
    }
}

impl<S: 'static> From<ReorderRowElement<S>> for Element<S> {
    fn from(element: ReorderRowElement<S>) -> Self {
        let select = element.widget.on_select.clone();
        // 第一个子控件是拖着时垫在底下的卡片；每个外面包一层 `Tab`，key 挪到它上面才对得上。
        let mut children = vec![Element::new(LiftCard {
            corner: Corner::Control,
        })];
        children.extend(
            element
                .tabs
                .into_iter()
                .enumerate()
                .map(|(index, mut tab)| {
                    let key = tab.key.take();
                    let mut wrapped = Element::new(Tab {
                        index,
                        select: select.clone(),
                        content: Content::new(tab),
                    });
                    wrapped.key = key;
                    wrapped
                }),
        );
        Element::with_children(element.widget, children)
    }
}

impl<S: 'static> Widget<S> for ReorderRow<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ReorderRow<S> = newer(newer_widget);
        self.gap = incoming.gap;
        self.frame = incoming.frame;
        self.least = incoming.least;
        self.selected = incoming.selected;
        self.on_select = incoming.on_select;
        self.on_middle_press = incoming.on_middle_press;
        self.on_move = incoming.on_move;
        self.on_pull = incoming.on_pull;
        // 可能多了少了：按新的一份重排。
        Change::LAYOUT
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        let Some((&card, tabs)) = children.split_first() else {
            return Extent::ZERO;
        };
        let room = constraints.inside(self.frame, cx.scale()).max;
        let gap = cx.px(self.gap);
        let gaps = gap * tabs.len().saturating_sub(1) as f32;
        let sizes = self.measure(cx, tabs, room.width - gaps, room.height);
        let height = sizes
            .iter()
            .fold(0.0_f32, |most, size| most.max(size.height));
        let content = self.slide.lay(sizes.iter().map(|size| size.width), gap);
        let size = constraints.fit(self.frame, Extent::new(content, height), cx.scale());
        let scrolled = self.scroll_to_selected(cx, content, size.width);
        // 卡片垫着谁谁就浮在上面，到卡片淡完：先放下的话卡片盖在它上面，指针也按到卡片上。
        for (index, tab) in tabs.iter().enumerate() {
            let y = (height - sizes[index].height) / 2.0;
            cx.place(*tab, self.slide.drawn(index) - scrolled, y);
            cx.lift(*tab, self.slide.carried() == Some(index));
        }
        if self.slide.is_moving() {
            cx.animate();
        }
        match self.slide.carried() {
            Some(index) => {
                let size = sizes[index];
                cx.measure(card, Constraints::tight(size.width, size.height));
                let y = (height - size.height) / 2.0;
                cx.place(card, self.slide.drawn(index) - scrolled, y);
            }
            None => {
                cx.measure(card, Constraints::tight(0.0, 0.0));
                cx.place(card, 0.0, 0.0);
            }
        }
        cx.lift(card, true);
        cx.fade(card, self.slide.lift());
        size
    }

    /// 放得下时不裁：浮起来的那个的影子落在外面。
    fn overflow(&self) -> Overflow {
        match self.across.has_room(1.0) || self.across.has_room(-1.0) {
            true => Overflow::Clip,
            false => Overflow::Visible,
        }
    }

    fn reveal(&mut self, area: Rect, bounds: Rect) -> Change {
        let scale = f64::from(self.across.scale());
        let start = self.across.pixel_offset() as f64 - f64::from(bounds.x);
        self.across.reveal(
            (f64::from(area.x) + start) / scale,
            (f64::from(area.right()) + start) / scale,
        );
        Change::ANIMATE
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let left = f64::from(cx.bounds().x) - self.across.pixel_offset() as f64;
        match *event {
            Event::Scroll {
                axis: Axis::Vertical,
                delta,
                ..
            } => self.turn(delta, cx),
            Event::Scroll { .. } => self.across.event(event, cx, WHEEL_STEP),
            Event::PointerPressed {
                x,
                button: PointerButton::Middle,
                ..
            } => {
                let (Some(index), Some(action)) = (
                    self.slide.index_at((x - left) as f32),
                    self.on_middle_press.clone(),
                ) else {
                    return Status::Ignored;
                };
                cx.update(|app| action(app, index));
                Status::Handled
            }
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                let Some(index) = self.slide.index_at((x - left) as f32) else {
                    return Status::Ignored;
                };
                if let Some(action) = self.on_select.clone() {
                    cx.update(|app| action(app, index));
                }
                if self.on_move.is_some() {
                    self.slide.press(index, x);
                    cx.capture_pointer();
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let Some(grabbed) = self.slide.grabbed() else {
                    return Status::Ignored;
                };
                self.pull(grabbed, (x, y), cx);
                // 拉在外面时它回到自己的位置上，别的不让位。
                let moved = match self.pulled {
                    Some(_) => self.slide.hold_back(),
                    None => self.slide.drag(x, cx.scale()),
                };
                cx.invalidate(moved.expect("刚看过按着"));
                Status::Handled
            }
            Event::PointerReleased { .. } => {
                if let Some(index) = self.pulled.take() {
                    let action = self.on_pull.clone().expect("有动作才拉得出去");
                    cx.update(|app| action(app, index, Pull::Dropped));
                }
                match self.slide.release() {
                    None => return Status::Ignored,
                    Some(Released::Pressed(_)) => return Status::Handled,
                    Some(Released::Returned) => {}
                    Some(Released::Moved { from, to }) => {
                        let action = self.on_move.clone().expect("按住时看过有");
                        cx.update(|app| action(app, from, to));
                    }
                }
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let (change, running) = self.slide.step(seconds);
        let across = self.across.animate(seconds);
        Animation {
            change: change | across.change,
            running: running || across.running,
            ..Animation::IDLE
        }
    }
}

impl<S: 'static> ReorderRow<S> {
    /// 按着第 `index` 个的指针挪到了 `(x, y)`：出了这一排、在外面挪、回来了，告诉应用。
    fn pull(&mut self, index: usize, (x, y): (f64, f64), cx: &mut EventCx<'_, S>) {
        let Some(action) = self.on_pull.clone() else {
            return;
        };
        let (bounds, scale) = (cx.bounds(), f64::from(cx.scale()));
        let reach = PULL_DISTANCE * scale;
        let outside = y < f64::from(bounds.y) - reach || y > f64::from(bounds.bottom()) + reach;
        let pull = match (outside, self.pulled.take()) {
            (true, _) => {
                self.pulled = Some(index);
                Pull::At((x / scale) as f32, (y / scale) as f32)
            }
            (false, Some(_)) => Pull::Back,
            (false, None) => return,
        };
        cx.update(|app| action(app, index, pull));
    }

    /// 各个排多大：占满的分剩下的，放不下的一起缩，都不窄过 `least`（本来就窄的按本来的）。
    fn measure(
        &self,
        cx: &mut LayoutCx<'_, S>,
        tabs: &[NodeId],
        room: f32,
        height: f32,
    ) -> Vec<Extent> {
        let least = cx.px(self.least);
        let fills = |cx: &LayoutCx<'_, S>, tab| matches!(cx.frame_of(tab).width, Length::Fill(_));
        let mut wanted: Vec<f32> = tabs
            .iter()
            .map(|tab| match fills(cx, *tab) {
                true => 0.0,
                false => {
                    let loose = Constraints::new(f32::INFINITY, height);
                    cx.measure(*tab, loose).width.ceil()
                }
            })
            .collect();
        let shared = tabs.iter().filter(|tab| fills(cx, **tab)).count() as f32;
        let share = ((room - wanted.iter().sum::<f32>()) / shared).max(least);
        for (width, tab) in wanted.iter_mut().zip(tabs) {
            if fills(cx, *tab) {
                *width = share;
            }
        }
        let floors: Vec<f32> = wanted.iter().map(|width| width.min(least)).collect();
        allocate(&wanted, &floors, room)
            .into_iter()
            .zip(tabs)
            .map(|(width, tab)| {
                let constraints = Constraints {
                    min: Extent::new(width, 0.0),
                    max: Extent::new(width, height),
                };
                cx.measure(*tab, constraints)
            })
            .collect()
    }

    /// 横着滚到哪（物理像素）：选着的那个换了、这一排变了，就滑到看得见它。第一次排版直接在那里。
    fn scroll_to_selected(&mut self, cx: &mut LayoutCx<'_, S>, content: f32, room: f32) -> f32 {
        let scale = cx.scale();
        let logical = |length: f32| f64::from(length / scale);
        self.across.arrange(logical(content), logical(room), scale);
        if let Some(index) = self.selected {
            let now = Some((index, self.slide.count(), room as i32));
            if self.revealed != now {
                let (start, length) = self.slide.slot(index);
                let (left, right) = (logical(start), logical(start + length));
                match self.revealed {
                    Some(_) => {
                        self.across.reveal(left, right);
                        cx.animate();
                    }
                    None => self.across.show(left, right, logical(room)),
                }
                self.revealed = now;
            }
        }
        self.across.arrange(logical(content), logical(room), scale) as f32
    }

    /// 滚轮上下转：满一格换到前一个、后一个，到头为止。反方向从头攒。
    fn turn(&mut self, delta: ScrollDelta, cx: &mut EventCx<'_, S>) -> Status {
        let (Some(selected), Some(select)) = (self.selected, self.on_select.clone()) else {
            return Status::Ignored;
        };
        let turned = match delta {
            ScrollDelta::Steps(steps) => steps,
            ScrollDelta::Pixels(pixels) => pixels / f64::from(cx.scale()) / WHEEL_STEP,
            ScrollDelta::Released => {
                self.turned = 0.0;
                return Status::Handled;
            }
        };
        if turned * self.turned < 0.0 {
            self.turned = 0.0;
        }
        self.turned += turned;
        let whole = self.turned.trunc();
        self.turned -= whole;
        let last = self.slide.count() - 1;
        let wanted = (selected as f64 + whole).clamp(0.0, last as f64) as usize;
        if wanted != selected {
            cx.update(|app| select(app, wanted));
        }
        Status::Handled
    }
}

/// 一排里的一个：悬停时垫上窗口那一块悬停底，键盘焦点能停在上面、按空格回车选上它，读屏软件看到的是一个标签。
/// 按下、拖由外面那一排认。
struct Tab<S: 'static> {
    index: usize,
    select: Option<IndexAction<S>>,
    content: Content<S>,
}

impl<S: 'static> Widget<S> for Tab<S> {
    /// 只摆内容，悬停底由窗口那一块画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Tab<S> = newer(newer_widget);
        self.index = incoming.index;
        self.select = incoming.select;
        self.content = incoming.content;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.content.take()])
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.select.is_some())
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.select
            .as_ref()
            .map(|_| Spot::filling(bounds, theme.radius.control, scale))
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match (event, self.select.clone()) {
            (Event::Activate(Pressed::Itself), Some(select)) => {
                let index = self.index;
                cx.update(move |app| select(app, index));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        self.select.is_some()
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        self.select.as_ref()?;
        let mut node = accesskit::Node::new(accesskit::Role::Tab);
        node.add_action(accesskit::Action::Click);
        Some(node)
    }
}
