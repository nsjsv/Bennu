//! 能拖着换顺序的一排（标签条）：按下一个就选上它，按住横着拖开它浮起来跟着指针走，别的滑开让出位置；松手报从
//! 第几个挪到第几个，应用在回调里改顺序，下一份描述就是新顺序，各个从松手时画的地方滑到新位置。中键按在一个上
//! 单独报（关掉这个标签）。里面自己接按下的（关闭按钮）照常点，从那里拖不起来。各个多宽和一排（[`crate::row`]）
//! 一样分：按内容的按内容，占满的分剩下的。

use std::rc::Rc;

use tondo::{accesskit, PointerButton, PointerShape, Rect};

use super::content::Content;
use super::layout::measure_line;
use super::press::hand;
use super::reorder::LiftCard;
use super::slide::{Released, Slide};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::{Corner, Theme};
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, Pressed, Status, Widget,
};

type IndexAction<S> = Rc<dyn Fn(&mut S, usize)>;
type MoveAction<S> = Rc<dyn Fn(&mut S, usize, usize)>;

pub struct ReorderRow<S: 'static> {
    gap: f32,
    frame: Frame,
    on_select: Option<IndexAction<S>>,
    on_middle_press: Option<IndexAction<S>>,
    on_move: Option<MoveAction<S>>,
    slide: Slide,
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
            slide: Slide::new(),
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
        let change = Change::layout_if(&(self.gap, self.frame), &(incoming.gap, incoming.frame));
        self.gap = incoming.gap;
        self.frame = incoming.frame;
        self.on_select = incoming.on_select;
        self.on_middle_press = incoming.on_middle_press;
        self.on_move = incoming.on_move;
        // 可能多了少了：按新的一份重排。
        change | Change::LAYOUT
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
        let sizes = measure_line(cx, tabs, Axis::Horizontal, room.width - gaps, room.height);
        let height = sizes
            .iter()
            .fold(0.0_f32, |most, size| most.max(size.height));
        let width = self.slide.lay(sizes.iter().map(|size| size.width), gap);
        // 卡片垫着谁谁就浮在上面，到卡片淡完：先放下的话卡片盖在它上面，指针也按到卡片上。
        for (index, tab) in tabs.iter().enumerate() {
            let y = (height - sizes[index].height) / 2.0;
            cx.place(*tab, self.slide.drawn(index), y);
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
                cx.place(card, self.slide.drawn(index), y);
            }
            None => {
                cx.measure(card, Constraints::tight(0.0, 0.0));
                cx.place(card, 0.0, 0.0);
            }
        }
        cx.lift(card, true);
        cx.fade(card, self.slide.lift());
        constraints.fit(self.frame, Extent::new(width, height), cx.scale())
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let left = f64::from(cx.bounds().x);
        match *event {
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
            Event::PointerMoved { x, .. } => match self.slide.drag(x, cx.scale()) {
                Some(change) => {
                    cx.invalidate(change);
                    Status::Handled
                }
                None => Status::Ignored,
            },
            Event::PointerReleased { .. } => {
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
        Animation {
            change,
            running,
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        match self.slide.is_dragging() {
            true => PointerShape::Grabbing,
            false => PointerShape::Default,
        }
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
