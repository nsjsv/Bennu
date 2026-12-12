//! 控件接口，以及排版、绘制、事件时控件拿到的上下文。

use std::any::Any;
use std::time::{Duration, Instant};

use tondo::{
    Color, ImeInput, KeyInput, Painter, PointerButton, PointerShape, Rect, ScrollDelta, TextSystem,
    WindowRequests,
};

use crate::element::Element;
use crate::theme::Theme;
use crate::tree::{NodeId, Tree};
use crate::units::{Constraints, Extent, Frame};

/// 新描述、事件或动画以后控件要多大动静：重画自己，重排（自己的尺寸或子控件的位置会变），
/// 开始动（值变了，要平滑过渡过去），用 `|` 合起来。只重排不重画是对的：位置、尺寸真变了，
/// 框架自己会重画。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    repaint: bool,
    relayout: bool,
    animate: bool,
    /// 要键盘焦点（真）或者交出焦点（假）。
    focus: Option<bool>,
}

impl Change {
    pub const NONE: Change = Change {
        repaint: false,
        relayout: false,
        animate: false,
        focus: None,
    };
    /// 自己画出来的样子变了。
    pub const PAINT: Change = Change {
        repaint: true,
        ..Change::NONE
    };
    /// 自己的尺寸或子控件的位置可能变了（滚动只挪子控件，自己的样子不变）。
    pub const LAYOUT: Change = Change {
        relayout: true,
        ..Change::NONE
    };
    /// 动画要推（开关的值变了，圆钮滑过去）。事件、悬停、焦点之后框架总会推一下，不用说。
    pub const ANIMATE: Change = Change {
        animate: true,
        ..Change::NONE
    };
    /// 要键盘焦点（描述里说这个输入框该有焦点）。
    pub const FOCUS: Change = Change {
        focus: Some(true),
        ..Change::NONE
    };
    /// 有焦点的话交出去。
    pub const BLUR: Change = Change {
        focus: Some(false),
        ..Change::NONE
    };

    /// 两个值比较，变了就要重画。
    pub fn paint_if<T: PartialEq>(old: &T, new: &T) -> Change {
        if old == new {
            Change::NONE
        } else {
            Change::PAINT
        }
    }

    /// 两个值比较，变了就要重排。
    pub fn layout_if<T: PartialEq>(old: &T, new: &T) -> Change {
        if old == new {
            Change::NONE
        } else {
            Change::LAYOUT
        }
    }

    pub(crate) fn repaints(self) -> bool {
        self.repaint
    }

    pub(crate) fn relayouts(self) -> bool {
        self.relayout
    }

    pub(crate) fn animates(self) -> bool {
        self.animate
    }

    pub(crate) fn focus(self) -> Option<bool> {
        self.focus
    }
}

impl std::ops::BitOr for Change {
    type Output = Change;

    fn bitor(self, other: Change) -> Change {
        Change {
            repaint: self.repaint || other.repaint,
            relayout: self.relayout || other.relayout,
            animate: self.animate || other.animate,
            focus: other.focus.or(self.focus),
        }
    }
}

impl std::ops::BitOrAssign for Change {
    fn bitor_assign(&mut self, other: Change) {
        *self = *self | other;
    }
}

/// 事件有没有被控件用掉；没用掉的交给父控件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ignored,
    Handled,
}

/// 控件这一帧的动画。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Animation {
    /// 推了这一帧以后看得出的变化。
    pub change: Change,
    /// 还没停，下一帧还要推。
    pub running: bool,
    /// 停下了，但过这么久要一个 [`Event::Wake`]（通知停留几秒后自己收起）。
    pub wake: Option<Duration>,
}

impl Animation {
    pub const IDLE: Animation = Animation {
        change: Change::NONE,
        running: false,
        wake: None,
    };
}

/// 子控件画到自己范围外面时怎么办。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overflow {
    /// 照常画出去（阴影、焦点环要用）。
    #[default]
    Visible,
    /// 裁到自己的范围里。
    Clip,
    /// 裁到自己的范围里，而且控件画自己时把整个范围清成一种颜色、盖掉底下所有东西。这样子控件
    /// 一起上下平移时，框架直接挪画布上的像素，只重画新露出来的一条；底下要是还透出别的东西，
    /// 挪过去的像素就错了。
    Scroll,
}

/// 控件看到的输入，坐标是窗口内的物理像素。
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    PointerMoved {
        x: f64,
        y: f64,
    },
    PointerPressed {
        x: f64,
        y: f64,
        button: PointerButton,
    },
    PointerReleased {
        x: f64,
        y: f64,
        button: PointerButton,
    },
    Scroll {
        x: f64,
        y: f64,
        delta: ScrollDelta,
    },
    Key(KeyInput),
    Ime(ImeInput),
    /// 指针进来、出去了（按住拖动时不换）。
    Hovered(bool),
    /// 键盘焦点来了、走了。
    Focused(bool),
    /// [`EventCx::wake_after`] 或 [`Animation::wake`] 定的时间到了。
    Wake,
    /// 自己开着的菜单该收起来了：在菜单外面按了指针，或者按了 Esc。
    Dismiss,
}

/// 浮在所有控件上面的一层。浮层不占父控件的地方，位置由框架按父控件和窗口定，不会被祖先裁掉。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// 贴着父控件下面弹出（下面放不下翻到上面），至少和父控件一样宽。开着时在它外面按指针
    /// 只会让它收起，不会点到底下的东西。
    Menu,
    /// 贴着父控件下面居中的提示，指针穿过它。
    Tip,
    /// 窗口底部居中的通知。
    Notice,
}

/// 子控件从哪来。
pub enum Children<S: 'static> {
    /// 用描述里给的。
    Given,
    /// 原来那一棵子树不动（`lazy` 的依赖没变）。
    Keep,
    /// 用控件自己生成的这一份（`lazy` 依赖变了；列表生成看得见的那几行）。
    New(Vec<Element<S>>),
}

/// 排版时自己管子控件的（列表滚动）给出的新子控件：留着原来的节点，或者从描述新建。
pub enum Slot<S: 'static> {
    Keep(NodeId),
    New(Element<S>),
}

/// 把盒子里的控件取回原来的类型。
pub trait AsAny: Any {
    fn into_any(self: Box<Self>) -> Box<dyn Any>;
    fn as_any(&self) -> &dyn Any;
}

impl<T: Any> AsAny for T {
    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// 同一种控件的新描述取回原来的类型。树只把同一种控件交给 [`Widget::merge`]。
pub fn newer<T: 'static, S: 'static>(widget: Box<dyn Widget<S>>) -> T {
    *widget
        .into_any()
        .downcast::<T>()
        .expect("树只把同一种控件交给 merge")
}

/// 一个控件。描述（`view` 返回的）和保留树里的节点是同一个类型：新描述来了，树调
/// [`Widget::merge`] 把属性换成新的，控件自己的状态（悬停、动画、光标）留着。
pub trait Widget<S: 'static>: AsAny {
    /// 换上同一种控件的新描述，返回要不要重排、重画。
    fn merge(&mut self, newer: Box<dyn Widget<S>>) -> Change;

    /// 子控件从哪来；大多数控件用描述里给的。
    fn children(&mut self, _app: &S) -> Children<S> {
        Children::Given
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    /// 在 `constraints` 里定下自己多大，并量好、摆好子控件。
    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent;

    /// 画自己（子控件框架会接着画）。画笔已经裁到这个控件的范围加上 [`Widget::reach`]。
    fn paint(&self, _painter: &mut Painter, _cx: &mut PaintCx<'_>) {}

    /// 画到自己范围外面多远（逻辑像素）：阴影、焦点环、光晕。
    fn reach(&self) -> f32 {
        0.0
    }

    fn overflow(&self) -> Overflow {
        Overflow::Visible
    }

    /// 画自己时读底下已经画好的像素（毛玻璃）：返回读像素的那块和要读到多远（物理像素）。
    /// 碰到那块的重画，框架会把要读的整个范围并进同一次重画：分开先后画的话，后画的那块会
    /// 读到已经盖上玻璃的旧像素。
    fn backdrop(&self, _bounds: Rect, _scale: f32) -> Option<(Rect, Rect)> {
        None
    }

    /// 是不是浮层，浮在哪一层。
    fn layer(&self) -> Option<Layer> {
        None
    }

    fn event(&mut self, _event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        Status::Ignored
    }

    fn focusable(&self) -> bool {
        false
    }

    /// 推进动画 `seconds` 秒。
    fn animate(&mut self, _seconds: f64) -> Animation {
        Animation::IDLE
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Default
    }

    /// 有焦点的输入控件里光标的位置（物理像素），输入法的候选框贴着它。
    fn text_cursor(&self, _bounds: Rect) -> Option<Rect> {
        None
    }
}

/// 排版、绘制都要用到的东西：字体、主题、缩放。
pub struct Shared {
    pub text: TextSystem,
    pub theme: Theme,
    pub scale: f32,
    /// 窗口底清成的颜色（透明窗口带透明度）。
    pub window: Color,
}

/// 排版时控件拿到的：量子控件、摆子控件、取字体和主题。
pub struct LayoutCx<'a, S: 'static> {
    pub(crate) tree: &'a mut Tree<S>,
    pub(crate) node: NodeId,
    pub(crate) shared: &'a mut Shared,
    pub(crate) app: &'a S,
}

impl<S: 'static> LayoutCx<'_, S> {
    pub fn scale(&self) -> f32 {
        self.shared.scale
    }

    pub fn theme(&self) -> &Theme {
        &self.shared.theme
    }

    pub fn text(&mut self) -> &mut TextSystem {
        &mut self.shared.text
    }

    pub fn app(&self) -> &S {
        self.app
    }

    /// 逻辑像素换成物理像素。
    pub fn px(&self, logical: f32) -> f32 {
        logical * self.shared.scale
    }

    /// 要排的子控件（不含浮层：浮层框架自己排）。
    pub fn children(&self) -> Vec<NodeId> {
        self.tree
            .children(self.node)
            .iter()
            .copied()
            .filter(|child| self.tree.widget(*child).layer().is_none())
            .collect()
    }

    /// 浮层子控件（菜单、提示）：要换样子时用 [`Self::update_child`]。
    pub fn floats(&self) -> Vec<NodeId> {
        self.tree
            .children(self.node)
            .iter()
            .copied()
            .filter(|child| self.tree.widget(*child).layer().is_some())
            .collect()
    }

    pub fn frame_of(&self, child: NodeId) -> Frame {
        self.tree.frame(child)
    }

    /// 量一个子控件：它在 `constraints` 里要多大（它的子控件也一并排好）。
    pub fn measure(&mut self, child: NodeId, constraints: Constraints) -> Extent {
        self.tree
            .layout_node(child, constraints, self.shared, self.app)
    }

    /// 把子控件放在离自己左上角 `(x, y)` 的地方（物理像素）。
    pub fn place(&mut self, child: NodeId, x: f32, y: f32) {
        self.tree.place(child, x, y);
    }

    /// 给子控件换上新描述（同一种控件），像重新生成描述时一样只动变了的。
    pub fn update_child(&mut self, child: NodeId, element: Element<S>) {
        self.tree.update(child, element, self.app);
    }

    /// 自己管子控件的（列表滚动）：子控件换成这一串，没留下的删掉。
    pub fn set_children(&mut self, slots: Vec<Slot<S>>) {
        self.tree.set_children(self.node, slots, self.app);
    }
}

/// 绘制时控件拿到的。
pub struct PaintCx<'a> {
    pub text: &'a mut TextSystem,
    pub theme: &'a Theme,
    pub scale: f32,
    /// 窗口底清成的颜色：[`Overflow::Scroll`] 的控件没有自己的底色时清成它。
    pub window: Color,
    /// 这个控件的范围（物理像素，已对齐到整像素）。
    pub bounds: Rect,
}

impl PaintCx<'_> {
    pub fn px(&self, logical: f32) -> f32 {
        logical * self.scale
    }
}

/// 处理事件时控件拿到的：改应用状态、要求重画、抓住指针、要焦点、定时、对窗口的请求。
pub struct EventCx<'a, S: 'static> {
    pub(crate) app: &'a mut S,
    pub(crate) tree: &'a Tree<S>,
    pub(crate) node: NodeId,
    pub(crate) scale: f32,
    pub(crate) now: Instant,
    pub(crate) outcome: Outcome,
}

/// 控件处理完一个事件以后要框架做的事。
#[derive(Default)]
pub(crate) struct Outcome {
    pub(crate) app_changed: bool,
    pub(crate) change: Change,
    pub(crate) capture: bool,
    pub(crate) wake: Option<Instant>,
    pub(crate) window: WindowRequests,
}

impl<S: 'static> EventCx<'_, S> {
    /// 改应用状态；改完框架会重新生成描述。
    pub fn update(&mut self, change: impl FnOnce(&mut S)) {
        change(self.app);
        self.outcome.app_changed = true;
    }

    /// 控件自己的样子变了（状态在控件里，不在应用里）。
    pub fn invalidate(&mut self, change: Change) {
        self.outcome.change |= change;
    }

    /// 按下以后一直到松开，指针事件都给我。
    pub fn capture_pointer(&mut self) {
        self.outcome.capture = true;
    }

    pub fn request_focus(&mut self) {
        self.outcome.change |= Change::FOCUS;
    }

    /// 有焦点的话交出去（输入框里按 Esc）。
    pub fn release_focus(&mut self) {
        self.outcome.change |= Change::BLUR;
    }

    /// 过 `delay` 以后给我一个 [`Event::Wake`]（悬停提示等半秒再出来）。每个控件只记一个，
    /// 再定一次就换成新的时间。到点之前窗口照样空闲，不为它画帧。
    pub fn wake_after(&mut self, delay: Duration) {
        self.outcome.wake = Some(self.now + delay);
    }

    /// 关窗口（自己画的关闭按钮）。
    pub fn close_window(&mut self) {
        self.outcome.window.close = true;
    }

    /// 按住标题栏拖窗口：交给窗口管理器拖。只在按下指针的事件里有用。
    pub fn begin_window_move(&mut self) {
        self.outcome.window.begin_move = true;
    }

    pub fn bounds(&self) -> Rect {
        self.tree.bounds(self.node)
    }

    /// 第 `index` 个子控件（含浮层）的范围：菜单开着时下拉框靠它认出点在哪一项。
    pub fn child_bounds(&self, index: usize) -> Option<Rect> {
        self.tree
            .children(self.node)
            .get(index)
            .map(|child| self.tree.bounds(*child))
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// 事件到的时间（触控板滑动按它算速度）。
    pub fn now(&self) -> Instant {
        self.now
    }
}
