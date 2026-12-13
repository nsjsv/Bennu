//! 控件接口，以及排版、绘制、事件时控件拿到的上下文。

use std::any::Any;
use std::time::{Duration, Instant};

use tondo::{
    accesskit, Axis, Color, Drag, ImeInput, KeyInput, Modifiers, Painter, PointerButton,
    PointerShape, Rect, ScrollDelta, TextSystem, Transfer, TransferKinds, WindowRequests,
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
    /// 读屏软件看得见的变了，样子之外没别的变（菜单里键盘停的那一项）。
    access: bool,
    /// 要键盘焦点（真）或者交出焦点（假）。
    focus: Option<bool>,
}

impl Change {
    pub const NONE: Change = Change {
        repaint: false,
        relayout: false,
        animate: false,
        access: false,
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
    /// 读屏软件看得见的变了，而排版、重新描述都不会经过（只重画的高亮挪了一项）：下次给读屏软件新树。
    pub const ACCESS: Change = Change {
        access: true,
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

    pub(crate) fn changes_access(self) -> bool {
        self.access
    }
}

impl std::ops::BitOr for Change {
    type Output = Change;

    fn bitor(self, other: Change) -> Change {
        Change {
            repaint: self.repaint || other.repaint,
            relayout: self.relayout || other.relayout,
            animate: self.animate || other.animate,
            access: self.access || other.access,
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
    /// 一直在动、不会自己停（转圈）：看不见时（滚出去了、被裁掉了）框架不推它、不为它要帧，
    /// 露出来再接着推。
    pub ambient: bool,
}

impl Animation {
    pub const IDLE: Animation = Animation {
        change: Change::NONE,
        running: false,
        wake: None,
        ambient: false,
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
    /// 滚了一个方向。按着 Shift 转滚轮是横着滚（框架已经换好了）。
    Scroll {
        x: f64,
        y: f64,
        axis: Axis,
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
    /// 自己要的剪贴板里的东西到了（[`EventCx::paste`]）。
    Pasted(Transfer),
    /// 别的程序拖着东西停在这里：能放就 [`EventCx::accept_drop`] 并用掉这个事件。
    DragOver {
        x: f64,
        y: f64,
        offered: TransferKinds,
    },
    /// 拖着的东西离开了（之前接过它的控件收到）。
    DragLeft,
    /// 放下了。
    Drop {
        x: f64,
        y: f64,
        transfer: Transfer,
    },
    /// 读屏软件要「按一下」。
    Activate(Pressed),
}

/// 读屏软件「按一下」按的是哪。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    Itself,
    /// 第几个子控件那一支，那边没人接（列表照它选中那一项）。
    Child(usize),
    /// 自己画的第几块（[`Widget::accessible_parts`]：菜单的一项、分段按钮的一段）。
    Part(usize),
}

/// 浮在所有控件上面的一层。浮层不占父控件的地方，位置由框架按父控件和窗口定，不会被祖先裁掉。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layer {
    /// 菜单：自己一块弹出的面，能超出窗口，贴着锚点弹。开着时在所有菜单外面按指针只会让它们
    /// 收起，不会点到底下的东西。
    Menu(Anchor),
    /// 贴着父控件下面居中的提示，指针穿过它。
    Tip,
    /// 窗口底部居中的通知。
    Notice,
    /// 盖住整个窗口的对话框。`modal`（开着）时点、按键都只到它里面，Tab 只在里面转，背后的快捷键
    /// 不响；关的时候还在缩回去，指针已经穿过它落到背后。
    Dialog { modal: bool },
}

/// 菜单贴着哪儿弹。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// 父控件里的这一块（逻辑像素，相对父控件左上角：x、y、宽、高）；`None` 是整个父控件，这时
    /// 往下弹的菜单至少和父控件一样宽（下拉框）。
    pub area: Option<(f32, f32, f32, f32)>,
    pub side: tondo::PopupSide,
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

    /// [`Overflow::Scroll`] 的控件里跟着滚的那一块（物理像素，`bounds` 是自己的范围）：滚动时
    /// 框架只挪这一块的像素，跟着滚的子控件也裁到这里面。钉在上面不滚的列头不在里面，滚的时候
    /// 不用重画，滚上去的行也不会画到它底下。
    fn scroll_area(&self, bounds: Rect) -> Rect {
        bounds
    }

    /// 钉在滚动区上不跟着滚的子控件（列头）：不裁到 [`Widget::scroll_area`] 里。
    fn pinned(&self) -> bool {
        false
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

    /// 描述里说一出现就该有键盘焦点（`.focused(true)`）：新建这个控件时框架替它要。已经在树上的
    /// 换描述时自己在 [`Widget::merge`] 里给 [`Change::FOCUS`]。
    fn wants_focus(&self) -> bool {
        false
    }

    /// 推进动画 `seconds` 秒。
    fn animate(&mut self, _seconds: f64) -> Animation {
        Animation::IDLE
    }

    /// 所在的菜单要收起了（它自己是菜单，或在收起的菜单里）：开始收起的动画。框架把整块菜单留在
    /// 原来的面上画，[`Widget::animate`] 说停了再拿掉；这期间不收事件、不排版。
    fn animate_out(&mut self) {}

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Default
    }

    /// 有焦点的输入控件里光标的位置（物理像素），输入法的候选框贴着它。
    fn text_cursor(&self, _bounds: Rect) -> Option<Rect> {
        None
    }

    /// 读屏软件看到的这个控件（AccessKit 的节点）：角色、名字、值、状态、能做的事。纯排版的（行、
    /// 列、间距、滚动）不出现，返回 `None`，子控件挂到上一层。位置、子节点框架来填。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        None
    }

    /// 自己画的、读屏软件要一块块念的（菜单的各项、分段按钮的各段），各一个节点，挂在
    /// [`Widget::accessibility`] 那个节点下面，位置自己填（和 [`AccessCx::bounds`] 同一套坐标）。
    fn accessible_parts(&self, _cx: &AccessCx<'_, S>) -> Vec<accesskit::Node> {
        Vec::new()
    }

    /// 给下面第一个读得出的控件起的名字：悬停提示的字（图标按钮自己没有字，读屏软件念它）。
    fn accessible_name(&self) -> Option<&str> {
        None
    }
}

/// 描述给读屏软件时控件拿到的。
pub struct AccessCx<'a, S: 'static> {
    pub(crate) tree: &'a Tree<S>,
    pub(crate) node: NodeId,
}

impl<S: 'static> AccessCx<'_, S> {
    /// 第 `index` 个子控件在读屏软件那边的编号（列表用它指出光标在哪一项）。
    pub fn child(&self, index: usize) -> accesskit::NodeId {
        access_id(self.tree.children(self.node)[index])
    }

    /// 自己画的第 `index` 块的编号（菜单用它指出键盘停在哪一项）。
    pub fn part(&self, index: usize) -> accesskit::NodeId {
        part_id(self.node, index)
    }

    /// 这个控件在它所在的面上的范围（物理像素）。
    pub fn bounds(&self) -> Rect {
        self.tree.bounds(self.node)
    }

    /// 它所在的面的缩放（菜单的面可以和窗口不一样）。
    pub fn scale(&self) -> f32 {
        self.tree.surface_scale(self.tree.surface(self.node))
    }
}

/// 换成读屏软件那边的矩形。
pub(crate) fn access_rect(rect: Rect) -> accesskit::Rect {
    accesskit::Rect {
        x0: f64::from(rect.x),
        y0: f64::from(rect.y),
        x1: f64::from(rect.right()),
        y1: f64::from(rect.bottom()),
    }
}

/// 读屏软件那边的编号最高一位：是控件自己画的一块（[`part_id`]），不是控件。
const PART: u64 = 1 << 63;

/// 节点在读屏软件那边的编号：就是节点编号（删了的节点不会被新节点顶替，代数不同），最高一位留给
/// [`part_id`]。代数用到第 2³¹ 代的那一格认不回来，读屏软件对它做的事不做。
pub(crate) fn access_id(id: NodeId) -> accesskit::NodeId {
    accesskit::NodeId(id.to_bits() & !PART)
}

/// 节点自己画的第 `part` 块的编号：标记 1 位、第几块 7 位、节点的位置 24 位、代数 32 位。位置、块数
/// 超不过（控件树里不会有一千多万个节点，菜单不会有一百多项）。
fn part_id(id: NodeId, part: usize) -> accesskit::NodeId {
    let bits = id.to_bits();
    let (generation, index) = (bits >> 32, bits & 0xff_ffff);
    accesskit::NodeId(PART | ((part as u64 & 0x7f) << 56) | (index << 32) | generation)
}

/// 读屏软件给的编号是哪个节点、它自己画的第几块。
pub(crate) fn access_target(id: accesskit::NodeId) -> (NodeId, Option<usize>) {
    let bits = id.0;
    if bits & PART == 0 {
        return (NodeId::from_bits(bits), None);
    }
    let (generation, index) = (bits & 0xffff_ffff, (bits >> 32) & 0xff_ffff);
    let part = ((bits >> 56) & 0x7f) as usize;
    (NodeId::from_bits((generation << 32) | index), Some(part))
}

/// 排版、绘制都要用到的东西：字体、主题、缩放。
pub struct Shared {
    pub text: TextSystem,
    pub theme: Theme,
    pub scale: f32,
    /// 窗口底清成的颜色（透明窗口带透明度）。
    pub window: Color,
    pub(crate) pictures: crate::widgets::picture::ScaledPictures,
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

    /// 挂着的浮层（菜单、提示）换成 `float`：开着、换了（换了种类、key 是新的一个）、收起（`None`）。
    /// 只挂一个；自己排的子控件原样留着。
    pub fn set_float(&mut self, float: Option<Element<S>>) {
        let existing = self
            .tree
            .children(self.node)
            .iter()
            .copied()
            .find(|child| self.tree.widget(*child).layer().is_some());
        match (float, existing) {
            (Some(float), Some(child)) => {
                self.update_child(child, float);
            }
            (float, existing) if float.is_some() || existing.is_some() => {
                let mut slots: Vec<Slot<S>> = self.children().into_iter().map(Slot::Keep).collect();
                slots.extend(float.map(Slot::New));
                self.set_children(slots);
            }
            _ => {}
        }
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

    /// 子控件（连同它的子孙）整块画多浓：1 照常，0 不画，中间的整块淡下去（淡入淡出）。
    pub fn fade(&mut self, child: NodeId, opacity: f32) {
        self.tree.fade(child, opacity);
    }

    /// 给子控件换上新描述，像重新生成描述时一样对上新旧：同一种、同一个 key 只动变了的，否则换成
    /// 新的一个。返回现在的子控件。
    pub fn update_child(&mut self, child: NodeId, element: Element<S>) -> NodeId {
        self.tree.update(child, element, self.app)
    }

    /// 自己管子控件的（列表滚动）：子控件换成这一串，没留下的删掉。
    pub fn set_children(&mut self, slots: Vec<Slot<S>>) {
        self.tree.set_children(self.node, slots, self.app);
    }

    /// 排版时才定下、要动起来的（按排出来的位置对上的果冻块、滚过去以后换了条目的悬停块）：
    /// 从下一帧起推 [`Widget::animate`]。推动画在排版之前，排版里才开始的动画不说就没人推。
    pub fn animate(&mut self) {
        self.tree.start_animating(self.node);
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
    pub(crate) modifiers: Modifiers,
    pub(crate) now: Instant,
    /// 悬停提示在不在挨个看（见 [`crate::widgets::tooltip::Tips`]）。
    pub(crate) tips_awake: bool,
    pub(crate) outcome: Outcome,
}

/// 控件处理完一个事件以后要框架做的事。
#[derive(Default)]
pub(crate) struct Outcome {
    pub(crate) app_changed: bool,
    pub(crate) change: Change,
    pub(crate) capture: bool,
    pub(crate) wake: Option<Instant>,
    pub(crate) close_menus: bool,
    /// 要关这个窗口（[`EventCx::close_window`]）。
    pub(crate) close_window: bool,
    pub(crate) window: WindowRequests,
    /// 拖出去时跟着指针的图照哪个节点做；没有就是处理事件的这个控件。
    pub(crate) drag_look: Option<NodeId>,
    /// 悬停提示出来了（`true`）、收起了。
    pub(crate) tip: Option<bool>,
}

impl<S: 'static> EventCx<'_, S> {
    /// 有提示亮着或刚收起不久：指针换到这里，提示不用再等半秒。
    pub(crate) fn tips_awake(&self) -> bool {
        self.tips_awake
    }

    /// 这个控件的悬停提示出来了（`true`）、收起了。
    pub(crate) fn tip_shown(&mut self, shown: bool) {
        self.outcome.tip = Some(shown);
    }

    /// 现在按着的 Ctrl、Shift 这些：点的时候看它决定是加选还是连选。
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    /// 看应用状态（不改）：拖出去时取要拖的东西。
    pub fn app(&self) -> &S {
        self.app
    }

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

    /// 放进剪贴板（复制、剪切）。
    pub fn copy(&mut self, transfer: Transfer) {
        self.outcome.window.copy = Some(transfer);
    }

    /// 读剪贴板里 `wanted` 这几种里的一种；读到了给我一个 [`Event::Pasted`]。
    pub fn paste(&mut self, wanted: TransferKinds) {
        self.outcome.window.paste = Some(wanted);
    }

    /// 把这些东西拖出去。只在按下指针以后的移动事件里有用。跟着指针走的图框架照这个控件此刻的
    /// 样子做。
    pub fn start_drag(&mut self, transfer: Transfer) {
        self.outcome.window.drag = Some(Drag {
            transfer,
            image: None,
        });
    }

    /// 同 [`Self::start_drag`]，跟着指针的图照 `look`（自己的子孙：列表里按住的那一格）做。
    pub(crate) fn start_drag_showing(&mut self, look: NodeId, transfer: Transfer) {
        self.start_drag(transfer);
        self.outcome.drag_look = Some(look);
    }

    /// 处理 [`Event::DragOver`] 时：拖着的东西能放在这里，放下时要 `wanted` 这几种里的一种。
    pub fn accept_drop(&mut self, wanted: TransferKinds) {
        self.outcome.window.accept_drop = Some(wanted);
    }

    /// 收起所有开着的菜单（点了菜单里的一项以后）。
    pub fn close_menus(&mut self) {
        self.outcome.close_menus = true;
    }

    /// 关这个控件所在的窗口（自己画的关闭按钮）：和窗口管理器的关闭一样交给 [`crate::App::close`]。
    pub fn close_window(&mut self) {
        self.outcome.close_window = true;
    }

    /// 按住标题栏拖窗口：交给窗口管理器拖。只在按下指针的事件里有用。
    pub fn begin_window_move(&mut self) {
        self.outcome.window.begin_move = true;
    }

    pub fn bounds(&self) -> Rect {
        self.tree.bounds(self.node)
    }

    /// 自己开着的弹出菜单在自己所在的面上占的那块（合成器摆好以后才知道，放不下时它会翻到另一边）：
    /// 菜单靠它看指针是不是在往子菜单那边走。
    pub fn popup_area(&self) -> Option<Rect> {
        self.tree.popup_area(self.node)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// 事件到的时间（触控板滑动按它算速度）。
    pub fn now(&self) -> Instant {
        self.now
    }
}
