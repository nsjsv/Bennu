//! 控件接口，以及排版、绘制时控件拿到的上下文（处理事件时的在 `event_cx`）。

use std::any::Any;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use tondo::{
    accesskit, Axis, Color, DragOrigin, Dropped, Frost, Image, ImeInput, KeyInput, Modifiers,
    Painter, PointerButton, PointerShape, Rect, ScrollDelta, SpringParams, TextSystem, Transfer,
    TransferKinds,
};

pub use crate::event_cx::EventCx;
pub(crate) use crate::event_cx::Outcome;

use crate::element::{Element, Key};
use crate::glow::{Look, Parking, Spot};
use crate::theme::{Corner, Grounds, Theme, Tone};
use crate::tree::{NodeId, Passing, Restyling, Takeover, Tree};
use crate::units::{Align, Constraints, Extent, Frame};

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
    /// 排完版以后要把 [`Widget::reveal_area`] 滚到看得见。
    reveal: bool,
}

impl Change {
    pub const NONE: Change = Change {
        repaint: false,
        relayout: false,
        animate: false,
        access: false,
        focus: None,
        reveal: false,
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
    /// 自己里面有一块要露出来（[`Widget::reveal_area`]）。
    pub const REVEAL: Change = Change {
        reveal: true,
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

    pub(crate) fn reveals(self) -> bool {
        self.reveal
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
            reveal: self.reveal || other.reveal,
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
    /// 看得出变了的只有自己里面这一小块（相对自己左上角，物理像素）：只重画它，不整个重画（输入框里闪、滑的
    /// 光标）。`change` 里要整个重画时用不着它。
    pub repaint: Option<Rect>,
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
        repaint: None,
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
    /// 正从这条边底下滑出来：伸到这条边外面的看不见，另外三边照常画出去。
    Cut(Edge),
    /// 裁到自己的范围里，而且控件画自己时把整个范围清成一种颜色、盖掉底下所有东西。这样子控件
    /// 一起上下平移时，框架直接挪画布上的像素，只重画新露出来的一条；底下要是还透出别的东西，
    /// 挪过去的像素就错了。
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

impl Edge {
    /// `area` 里没伸到 `bounds` 这条边外面的那一块。
    pub(crate) fn cut(self, area: Rect, bounds: Rect) -> Rect {
        let (left, top, right, bottom) = (area.x, area.y, area.right(), area.bottom());
        match self {
            Edge::Left => Rect::from_edges(left.max(bounds.x), top, right, bottom),
            Edge::Top => Rect::from_edges(left, top.max(bounds.y), right, bottom),
            Edge::Right => Rect::from_edges(left, top, right.min(bounds.right()), bottom),
            Edge::Bottom => Rect::from_edges(left, top, right, bottom.min(bounds.bottom())),
        }
    }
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
    /// 按着的修饰键变了（按下、松开 Ctrl 这些），只交给拿着焦点的控件。
    Modifiers(Modifiers),
    Ime(ImeInput),
    /// 指针进来、出去了（按住拖动时不换）。
    Hovered(bool),
    /// 指针停在上面时按了键、按下了指针：人已经动手了，停着引出来的说明收起来（[`crate::tooltip`]）。指针在的那条
    /// 路上每一层都收到。
    HoverSpent,
    /// 键盘焦点来了、走了。
    Focused(bool),
    /// 窗口成了正用着的、换到后台了，只交给拿着焦点的控件：焦点还在它这里，但打字到不了，光标这些藏起来。
    /// 来焦点时窗口在不在用看 [`EventCx::window_state`]。
    WindowActive(bool),
    /// 焦点的样子显出来（用键盘挪到了这里）、藏起来（指针按下、挪到了别的控件上）。和悬停一样，拿着焦点的控件
    /// 和它的祖先都收到（包着图标按钮的提示也出来）。窗口里由那一块悬停底显（[`crate::glow`]），浮层里的控件
    /// 自己显：照悬停那样画。
    ShowFocus(bool),
    /// 拿着焦点时，指针在窗口别处按下了（没按在自己身上，焦点也没被别的控件要走）。输入框、能选的字借此交出焦点
    /// （打完字点别处就不再往框里打）；列表不理，点工具栏的按钮以后方向键照样选。
    PressedElsewhere,
    /// [`EventCx::wake_after`] 或 [`Animation::wake`] 定的时间到了。
    Wake,
    /// 自己开着的菜单该收起来了：在菜单外面按了指针，或者按了 Esc。窗口里挂着的下拉（[`Layer::Dropdown`]）外面
    /// 按了指针也是。
    Dismiss,
    /// 自己要的剪贴板里的东西到了（[`EventCx::paste`]）。
    Pasted(Transfer),
    /// 应用要在键盘这头打开右键菜单（[`crate::App::keyboard_menu`]）：`(x, y)` 是弹在哪（窗口里的物理像素）。
    /// 从拿着焦点的控件往上交，第一个有右键菜单的接。
    MenuKey {
        x: f64,
        y: f64,
    },
    /// 拖着东西停在这里（`origin` 说是不是本程序自己拖出来的）：能放就 [`EventCx::accept_drop`] 并用掉这个事件。
    DragOver {
        x: f64,
        y: f64,
        offered: TransferKinds,
        origin: DragOrigin,
    },
    /// 拖着的东西离开了（之前接过它的控件收到）。
    DragLeft,
    /// 别处按住的控件拖着东西从这里过（[`EventCx::carry`]），指针在 `(x, y)`（窗口坐标，物理像素）：要接就用掉。
    /// 指针还归按住的那个，松手也是它收到。
    CarryOver {
        x: f64,
        y: f64,
    },
    /// 按住拖着的东西离开了、放下了（之前接过它的控件收到，放下时在按住的那个收到松开以后）。
    CarryLeft,
    /// 放下了；`origin` 说是不是本程序自己拖出来的。
    Drop {
        x: f64,
        y: f64,
        transfer: Dropped,
        origin: DragOrigin,
    },
    /// 读屏软件要「按一下」。
    Activate(Pressed),
    /// 自己开的菜单里点了一项（控件自己带的菜单：输入框、能选的字的复制、全选）。
    Command(u32),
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

/// 再点一下时做的事（[`Widget::pressed_again`]）。
pub type PressAgain<S> = std::rc::Rc<dyn Fn(&mut S)>;

/// 浮在所有控件上面的一层。浮层不占父控件的地方，位置由框架按父控件和窗口定，不会被祖先裁掉。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layer {
    /// 菜单：自己一块弹出的面，能超出窗口，贴着锚点弹。开着时在所有菜单外面按指针只会让它们
    /// 收起，不会点到底下的东西。
    Menu(Anchor),
    /// 贴着父控件下面居中的提示，指针穿过它。
    Tip,
    /// 贴着父控件上面、正中在离它左边 `center`（逻辑像素）处的一块，指针穿过它。
    Above { center: f32 },
    /// 从父控件里拖出去的一块，左上角离父控件的左上角这么远（物理像素）；出了窗口也不拽回来，指针穿过它。
    Carried { left: i32, top: i32 },
    /// 窗口底部居中的通知。
    Notice,
    /// 贴着父控件下面、至少和它一样宽的一块，在窗口里盖住下面的东西（输入框的补全 [`crate::suggestions`]、
    /// 按钮下面弹出的小面板 [`crate::popover`]）：接指针，在它外面按了父控件收到 [`Event::Dismiss`]。
    Dropdown,
    /// 浮在父控件上面、盖着它的一块（原地改名的框，[`crate::in_place`]）：里面的字离边 `inset`（逻辑像素，左右、上下）
    /// 远，正对着父控件的字；比父控件宽的按 `align` 往一边、往两边长。接指针，不出外面最近的滚动区。
    Over { align: Align, inset: (f32, f32) },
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
    /// 用 `now` 这一份；`gone` 是已经不在里面、还要留一会儿淡掉的几个的 key：停在现在的样子（[`LayoutCx::freeze`]），依次
    /// 跟在后面。不再报的就拿掉。
    Lingering {
        now: Vec<Element<S>>,
        gone: Vec<Key>,
    },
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

    /// 它所在的内容开始退场（[`LayoutCx::inert`]）：开着的菜单收起。退场的内容应用已经不描述了，菜单里有什么却是现问
    /// 应用的，问不到就没法排。
    fn leave(&mut self) -> Change {
        Change::NONE
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    /// 在 `constraints` 里定下自己多大，并量好、摆好子控件。
    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent;

    /// 画自己（子控件框架会接着画）。画笔已经裁到这个控件的范围加上 [`Widget::reach`]。
    fn paint(&self, _painter: &mut Painter, _cx: &mut PaintCx<'_>) {}

    /// 自己画不画东西（不算子控件）。只摆放子控件的（行、列、折行、展开、换页）返回假：它们长高变矮、挪了位置
    /// 时框架不整块重画它，只重画真挪了、变了的子控件。不然里面一小块展开，从它往上每一层容器都变高，整个
    /// 滚动区每帧都要重画。画不画由描述定的（有没有底色）照描述答。
    fn paints(&self) -> bool {
        true
    }

    /// 画到自己范围外面多远（逻辑像素）：阴影、焦点环、光晕。
    fn reach(&self) -> f32 {
        0.0
    }

    /// 自己垫了一块底时是哪种，没有的是 `None`。里面的滚动区、钉在上面的列头照它清：滚动时直接挪像素，底得
    /// 是它自己画的一整块。
    fn ground(&self) -> Option<Tone> {
        None
    }

    fn overflow(&self) -> Overflow {
        Overflow::Visible
    }

    /// [`Overflow::Clip`]、[`Overflow::Scroll`] 的控件把子控件裁到哪（物理像素，`bounds` 是自己的范围）。内容能从旁边
    /// 浮着的面板底下滑过去的（[`crate::Strip::slides_under`]），滑出去的那一截也在里面：照样画，也照样点得到。
    fn clip_area(&self, bounds: Rect) -> Rect {
        bounds
    }

    /// 圆角的底上，四边都是直的那一截（物理像素，`bounds` 是自己的范围）。里面的滚动区只在这里清底、挪像素：到了圆角
    /// 弯着的地方，方的一块会把圆角盖掉。`None` 是不管里面的。
    fn straight_part(&self, _bounds: Rect) -> Option<Rect> {
        None
    }

    /// 浮在旁边的内容上面的面板（悬浮的侧栏）。有内容滑到它底下（[`Widget::clip_area`]）时它是毛玻璃：读底下的像素
    /// （[`Widget::backdrop`]），里面的滚动区不清底；没有时自己垫底，和别的控件一样省着画。
    fn floats(&self) -> bool {
        false
    }

    /// [`Overflow::Scroll`] 的控件里跟着滚的那一块（物理像素，`bounds` 是自己的范围）：滚动时
    /// 框架只挪这一块的像素，跟着滚的子控件也裁到这里面。钉在上面不滚的列头不在里面，滚的时候
    /// 不用重画，滚上去的行也不会画到它底下。
    fn scroll_area(&self, bounds: Rect) -> Rect {
        bounds
    }

    /// [`Overflow::Scroll`] 的控件里看得清跟着滚的子控件的那块（物理像素）：[`Widget::scroll_area`] 去掉压在上面的
    /// 顶栏（内容从它的毛玻璃底下滚过去）。窗口的悬停底垫在跟着滚的控件上时只画在这里面。
    fn scroll_view(&self, bounds: Rect) -> Rect {
        self.scroll_area(bounds)
    }

    /// 往 [`Overflow::Scroll`] 的控件里飞的（[`crate::morph`]）路上哪里看得见：落下以后露得出来的是 `lane`，整块地方是
    /// `area`。只在滚的方向上裁，这里是上下滚的。
    fn flight_area(&self, lane: Rect, area: Rect) -> Rect {
        Rect::from_edges(area.x, lane.y, area.right(), lane.bottom())
    }

    /// [`Overflow::Scroll`] 的控件自己画的底有花样（隔行的条纹）时，花样的左上角离控件的左上角多远（物理像素）。挪像素
    /// 会把底一起挪走：只有花样和子控件挪得一样多（滚动）才能挪，条目在不动的条纹上滑时不能。底是一整块颜色的没有。
    fn pattern_origin(&self) -> Option<(i32, i32)> {
        None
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

    /// 指针在它上面时，窗口那一块悬停底垫成什么样（[`crate::glow`]）。`None` 是不要悬停底（灰的、
    /// 自己有底色的）。`bounds` 是自己的范围（物理像素）。
    fn hover_spot(&self, _bounds: Rect, _scale: f32, _theme: &Theme) -> Option<Spot> {
        None
    }

    /// 是不是侧栏的项（[`crate::glow`]）：侧栏那一块悬停底在这些项之间滑、停在指针最后经过的那一项上，
    /// 还没经过时停在选中的那一项上。样子按 [`Widget::hover_spot`]。
    fn glow_parking(&self) -> Parking {
        Parking::Elsewhere
    }

    /// 指针穿过它和它的子孙，点到、悬停、拖着经过的都是底下的（跟着指针走的那一项的影子）。
    fn passes_pointer(&self) -> bool {
        false
    }

    /// 装着它的列表里已经只选中了这一项，又点在它上面时做什么（点两次改名）。
    fn pressed_again(&self) -> Option<PressAgain<S>> {
        None
    }

    /// 是不是浮层，浮在哪一层。
    fn layer(&self) -> Option<Layer> {
        None
    }

    /// 换了样子还是同一个东西（[`crate::morph`]），`bounds` 是自己的范围。
    fn morph(&self, _bounds: Rect) -> Option<Morphing> {
        None
    }

    /// 它大的那一份（[`Morphing::origin`]）换走了：从窗口里的 `from` 飞回自己的地方，按 `pace` 这么快；飞到半路又被大的接着
    /// 长大的没有 `from`，在自己的地方淡入。
    fn recall(&mut self, _from: Option<Departure>, _pace: SpringParams) -> Change {
        Change::NONE
    }

    /// 自己画着的是哪张图：从它这里飞走的像素不够时，路上借它的（[`Departure`]）。
    fn picture(&self) -> Option<Image> {
        None
    }

    /// 里面飞着的画在它里面所有东西的上面（[`crate::stage`]）。
    fn is_stage(&self) -> bool {
        false
    }

    fn event(&mut self, _event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        Status::Ignored
    }

    /// 拿着焦点时从键盘打开的右键菜单弹在哪（窗口里的物理像素）：对着选中的那一项。`None` 是按自己的左上角。
    fn menu_anchor(&self, _bounds: Rect, _scale: f32) -> Option<(f64, f64)> {
        None
    }

    /// 能用 Tab 挪到、拿键盘焦点。拿着焦点、焦点显出来时按空格、回车，先交 [`Event::Key`]，没用掉再交
    /// [`Event::Activate`]（和读屏软件按一下一样）。
    fn focusable(&self) -> bool {
        false
    }

    /// 一出现就要露出自己里面的一块（打开时就停在某一处）；之后要的回 [`Change::REVEAL`]。
    fn wants_reveal(&self) -> bool {
        false
    }

    /// 要露出来的那一块（物理像素，窗口坐标）：排完版以后问，`bounds` 是自己的范围。
    fn reveal_area(&self, _bounds: Rect) -> Option<Rect> {
        None
    }

    /// 子孙里 `area` 这一块（物理像素，窗口坐标）要露出来（键盘把焦点挪到了它上面）：滚的控件滚到看得见它。
    /// `bounds` 是自己的范围。
    fn reveal(&mut self, _area: Rect, _bounds: Rect) -> Change {
        Change::NONE
    }

    /// 子孙拖着选到了边上（[`EventCx::scroll_by`]）：滚的控件往下滚 `distance` 逻辑像素（往上是负的），交回要怎么
    /// 更新；不会滚的是 `None`，接着问再外面一层。
    fn scroll_by(&mut self, _distance: f64) -> Option<Change> {
        None
    }

    /// 自己露在外面的是哪一截（上沿、下沿，物理像素，相对自己的上沿）：长文章没排的块先按估的高占着地方，露出来了
    /// 在这里排好。高变了就返回看着的内容往下挪了多少（没挪是 0）：框架重新排一遍，外面的滚动区跟着挪这么多，看着的
    /// 不动。排版时叫过 [`LayoutCx::unfold_in_sight`] 的才会来问，每次排完版、定范围之前问，直到 `None`。
    fn unfold(&mut self, _sight: Range<f32>, _text: &mut TextSystem) -> Option<f32> {
        None
    }

    /// 里面看着的内容自己往下挪了 `distance` 逻辑像素（[`Self::unfold`]）：滚的控件跟着挪、交回要怎么更新，看着的
    /// 不动、正滚着的接着滚；不会滚的是 `None`，接着问再外面一层。
    fn follow(&mut self, _distance: f64) -> Option<Change> {
        None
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
    /// 系统的字体缩放（[`tondo::SystemSettings::text_scale`]）：排字时乘上。
    pub text_scale: f32,
    /// 应用给的框架用字（[`crate::App::labels`]）。
    pub labels: Rc<crate::Labels>,
    /// 垫在最底下的几种底，透明窗口的带透明度。
    pub(crate) grounds: Grounds,
    /// 透明的地方透得出后面（[`tondo::WindowState::composited`]）。
    pub(crate) composited: bool,
    /// 正在画的地方垫着什么底（[`Widget::ground`]）。
    pub(crate) ground: Color,
    pub(crate) pictures: crate::widgets::picture::ScaledPictures,
    /// 正在画的地方归不归窗口那一块悬停底管，它这一帧什么样。
    pub(crate) underglow: Underglow,
    /// 窗口那一块悬停底这一帧什么样，不管正画着哪里。
    pub(crate) window_glow: Option<Look>,
    /// 这次重画里底下没变的那块玻璃：用画布上糊好的那一份（[`Tree::take_damage`]）。
    pub(crate) kept_glass: Option<NodeId>,
    /// 拖进这个窗口来的东西是谁拖的（[`LayoutCx::incoming_drag`]）。
    pub(crate) incoming_drag: Option<tondo::DragOrigin>,
}

/// 画的时候窗口那一块悬停底（[`crate::glow`]）在不在。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Underglow {
    /// 浮层、弹出面、拖着走的图：不归它管，控件自己画悬停底。
    Absent,
    /// 窗口里：悬停底归它管；`None` 是这一帧不画（在家、淡没了）。
    Window(Option<Look>),
}

impl Shared {
    /// 画浮层、拖着走的图这些不归悬停底管的：画的时候先拿开它。
    /// 画垫着 `ground` 的那些。
    pub(crate) fn on_ground<R>(&mut self, ground: Color, paint: impl FnOnce(&mut Self) -> R) -> R {
        let outer = std::mem::replace(&mut self.ground, ground);
        let painted = paint(self);
        self.ground = outer;
        painted
    }

    /// 画整块淡着的一组：先画在一层透明的上面，再盖到底下已经画好的底上。组里的底留着透明，露出来的正是那块
    /// 底；再垫一遍的话，半透明的底叠成两层，淡完那一下又变回一层，会闪。
    pub(crate) fn see_through<R>(&mut self, paint: impl FnOnce(&mut Self) -> R) -> R {
        let sheet = std::mem::replace(&mut self.grounds.sheet, Color::TRANSPARENT);
        let painted = self.on_ground(Color::TRANSPARENT, paint);
        self.grounds.sheet = sheet;
        painted
    }

    /// `below` 上面再垫了 `tone`，这时底是什么颜色：纸和悬浮的侧栏是换上去的，别的是叠上去的。
    pub(crate) fn ground_color(&self, tone: Tone, below: Color) -> Color {
        match tone {
            Tone::Sheet => self.grounds.sheet,
            Tone::Rail => self.grounds.rail,
            tone => self.theme.palette.tone(tone).laid_on(below),
        }
    }

    pub(crate) fn without_glow<R>(&mut self, paint: impl FnOnce(&mut Self) -> R) -> R {
        let underglow = std::mem::replace(&mut self.underglow, Underglow::Absent);
        let painted = paint(self);
        self.underglow = underglow;
        painted
    }
}

/// 排版时控件拿到的：量子控件、摆子控件、取字体和主题。
pub struct LayoutCx<'a, S: 'static> {
    pub(crate) tree: &'a mut Tree<S>,
    pub(crate) node: NodeId,
    pub(crate) shared: &'a mut Shared,
    pub(crate) app: &'a S,
}

impl<'a, S: 'static> LayoutCx<'a, S> {
    pub fn scale(&self) -> f32 {
        self.shared.scale
    }

    pub fn theme(&self) -> &Theme {
        &self.shared.theme
    }

    pub fn text(&mut self) -> &mut TextSystem {
        &mut self.shared.text
    }

    /// 应用的状态。借的是排这一遍的整个过程：拿着它照样能排字（[`LayoutCx::text`]），按应用里的数据排版的控件
    /// （按需读的大文档）不用先拷一份。
    pub fn app(&self) -> &'a S {
        self.app
    }

    /// 逻辑像素换成物理像素。
    pub fn px(&self, logical: f32) -> f32 {
        logical * self.shared.scale
    }

    /// 拖进窗口里来的东西是谁拖的；没有拖着东西进来是 `None`。拖着东西进来、走了框架都整窗重排一遍：要跟着
    /// 变样子的（侧栏空着的那组露出小标题当落点）排版时看它。
    pub fn incoming_drag(&self) -> Option<tondo::DragOrigin> {
        self.shared.incoming_drag
    }

    /// 字号（逻辑像素）换成排字用的物理像素：再乘上系统的字体缩放。
    pub fn font_px(&self, logical: f32) -> f32 {
        logical * self.shared.scale * self.shared.text_scale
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
    /// 只挂一个；自己排的子控件原样留着。返回挂着的那个。
    pub fn set_float(&mut self, float: Option<Element<S>>) -> Option<NodeId> {
        match (float, self.float()) {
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
        self.float()
    }

    /// `child` 里面有菜单开着（刚量过它，开关菜单都要重排）。
    pub(crate) fn holds_menu(&self, child: NodeId) -> bool {
        matches!(self.tree.widget(child).layer(), Some(Layer::Menu(_)))
            || self
                .tree
                .children(child)
                .iter()
                .any(|child| self.holds_menu(*child))
    }

    /// 挂着的浮层（[`Self::set_float`]）。
    pub(crate) fn float(&self) -> Option<NodeId> {
        self.tree
            .children(self.node)
            .iter()
            .copied()
            .find(|child| self.tree.widget(*child).layer().is_some())
    }

    pub fn frame_of(&self, child: NodeId) -> Frame {
        self.tree.frame(child)
    }

    /// 量一个子控件：它在 `constraints` 里要多大（它的子控件也一并排好）。
    pub fn measure(&mut self, child: NodeId, constraints: Constraints) -> Extent {
        self.tree
            .layout_node(child, constraints, self.shared, self.app)
    }

    /// 只排了露出来的那些：排完以后每次都来问露着的是哪一截（[`Widget::unfold`]）。
    pub(crate) fn unfold_in_sight(&mut self) {
        self.tree.unfold_in_sight(self.node);
    }

    /// 把子控件放在离自己左上角 `(x, y)` 的地方（物理像素）。
    pub fn place(&mut self, child: NodeId, x: f32, y: f32) {
        self.tree.place(child, x, y);
    }

    /// 标签是 `tag` 的 [`crate::morph`] 上一次排版画在哪（窗口里的物理像素），它从那里飞过来；那时不在的没有。
    pub(crate) fn morphed_from(&mut self, tag: Key) -> Option<Departure> {
        self.tree.morphed_from(tag)
    }

    /// 大的要从小的那份（标签是 `home`）长大：小的上一次排版画在哪（[`Tree::pick_up`]）。
    pub(crate) fn pick_up(&mut self, home: Key, pace: SpringParams) -> Option<Departure> {
        self.tree.pick_up(home, pace)
    }

    /// `child` 里标了 [`crate::morph`] 的那一块，现在画在哪。
    pub(crate) fn morph_inside(&self, child: NodeId) -> Option<(Morphing, Rect)> {
        self.tree.morph_inside(child)
    }

    /// `child` 里画着的那张图。
    pub(crate) fn picture_inside(&self, child: NodeId) -> Option<Image> {
        self.tree.picture_inside(child)
    }

    /// 换走的 `leaving` 里的大图，小的那份（标签是 `home`）从那里飞回自己的地方（[`Tree::send_home`]）。
    pub(crate) fn send_home(&mut self, home: Key, leaving: NodeId, pace: SpringParams) {
        self.tree.send_home(home, leaving, pace);
    }

    /// 正在排换了样子的内容（[`LayoutCx::restyling`]）：这一次才排出来的东西要有个来处，飞过来、滑出来或者淡入。
    pub(crate) fn is_restyling(&self) -> bool {
        !matches!(self.tree.restyling(), Restyling::No)
    }

    /// 正在排的是一整份新的，接着换走的那一份（[`LayoutCx::taking_over`]）。
    pub(crate) fn takes_over(&self) -> Option<Takeover> {
        match self.tree.restyling() {
            Restyling::After(before) => Some(before.clone()),
            Restyling::No | Restyling::Yes => None,
        }
    }

    /// 排 `layout` 里的子控件；`restyled` 是它们换了样子（列表↔网格、整块换成另一种控件）：里面的
    /// [`crate::morph`] 从上次画的地方飞过来，上次没有的淡入。别的时候（滚动、换排序、拖宽）一直在的跟着就变，不飞。
    pub(crate) fn restyling<R>(
        &mut self,
        restyled: bool,
        layout: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if !restyled {
            return layout(self);
        }
        let outer = self.tree.set_restyling(Restyling::Yes);
        let laid_out = layout(self);
        self.tree.set_restyling(outer);
        laid_out
    }

    /// 排 `layout` 里的子控件，只是路上的一帧，下一帧又是别的大小：图缩得快就行，落下以后再缩清楚；多大不算数，不去告诉应用。
    /// 来的地方画着 `picture`。
    pub(crate) fn in_passing<R>(
        &mut self,
        picture: Option<Image>,
        layout: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let outer = self.tree.set_passing(Some(Passing { picture }));
        let laid_out = layout(self);
        self.tree.set_passing(outer);
        laid_out
    }

    /// 正在排的只是路上的一帧（[`LayoutCx::in_passing`]）。
    pub(crate) fn is_in_passing(&self) -> bool {
        self.tree.passing().is_some()
    }

    /// 路上来的地方画着的图。
    pub(crate) fn picture_left(&self) -> Option<&Image> {
        self.tree.passing()?.picture.as_ref()
    }

    /// 排 `layout` 里的子控件：换来的一整份新的，里面的 [`crate::morph`] 接着 `before` 长大。
    pub(crate) fn taking_over<R>(
        &mut self,
        before: Takeover,
        layout: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let outer = self.tree.set_restyling(Restyling::After(before));
        let laid_out = layout(self);
        self.tree.set_restyling(outer);
        laid_out
    }

    /// 换走的 `child` 停在现在的样子（[`Tree::freeze`]）。
    pub(crate) fn freeze(&mut self, child: NodeId) {
        self.tree.freeze(child);
    }

    /// 换走的 `child` 留在窗口里现在的地方（[`Tree::leave_in_place`]），不用再摆它。
    pub(crate) fn leave_in_place(&mut self, child: NodeId) {
        self.tree.leave_in_place(child);
    }

    /// 换来的 `child` 画在正在淡掉的旧内容上面，旧的从空处露出来（[`Tree::lay_over`]）；`false` 是旧的淡完了。
    pub(crate) fn lay_over(&mut self, child: NodeId, over: bool) {
        self.tree.lay_over(child, over);
    }

    /// 换走的 `child` 里飞到新内容里去了的不再画（[`Tree::hide_flown`]）。
    pub(crate) fn hide_flown(&mut self, child: NodeId) {
        self.tree.hide_flown(child);
    }

    /// 子控件（连同它的子孙）整块画多浓：1 照常，0 不画，中间的整块淡下去（淡入淡出）。
    pub fn fade(&mut self, child: NodeId, opacity: f32) {
        self.tree.fade(child, opacity);
    }

    /// 子控件（连同子孙）上面 `cut` 物理像素高的一截不画（[`Tree::cut`]）；0 是整个都画。
    pub fn cut(&mut self, child: NodeId, cut: i32) {
        self.tree.cut(child, cut);
    }

    /// 子控件抬起来，画在别的子控件上面（拖着换位置的那一行从别的行上面滑过去）；`false` 放回描述里
    /// 的顺序。
    pub fn lift(&mut self, child: NodeId, lifted: bool) {
        self.tree.lift(child, lifted);
    }

    /// 子控件里横着滚过去的内容到它的边为止，不滑到外面去（[`Widget::clip_area`]）。
    pub(crate) fn confine(&mut self, child: NodeId, confined: bool) {
        self.tree.confine(child, confined);
    }

    /// 子控件（连同子孙）在退场：照常排、画，但点不到、Tab 不到、读屏不念，拿着的焦点交出来。应用已经
    /// 不再描述它（收起的内容、换走的页），里面的回调是旧的。`false` 回到能用（半路又展开了）。
    pub fn inert(&mut self, child: NodeId, inert: bool) {
        self.tree.set_inert(child, inert);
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

    /// 弹出面（菜单）用：合成器摆好它了没有。
    pub(crate) fn popup_placed(&self) -> bool {
        self.tree.popup_placed(self.node)
    }

    /// 弹出面（菜单）用：开它的控件被悬停底包着的样子，在菜单自己的坐标里（[`Tree::opener_spot`]）。
    pub(crate) fn opener_spot(&self) -> Option<Spot> {
        self.tree.opener_spot(self.node, &self.shared.theme)
    }

    /// 弹出面（菜单）用：开它的控件所在的面上的一块换到菜单自己的坐标里（[`Tree::menu_local`]）。
    pub(crate) fn menu_local(&self, rect: Rect) -> Option<Rect> {
        self.tree.menu_local(self.node, rect)
    }

    /// 排版时才定下、要动起来的（按排出来的位置对上的果冻块、滚过去以后换了条目的悬停块）：
    /// 从下一帧起推 [`Widget::animate`]。推动画在排版之前，排版里才开始的动画不说就没人推。
    pub fn animate(&mut self) {
        self.tree.start_animating(self.node);
    }
}

/// 飞着的从哪里来：窗口里的哪一块（物理像素），那里画着的图。
#[derive(Clone)]
pub struct Departure {
    pub area: Rect,
    pub picture: Option<Image>,
}

/// [`crate::morph`] 这一帧在哪。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Morphing {
    /// 框架按它记下每次画在哪，下一次新出现的同一个标签从那里来。
    pub tag: Key,
    /// 同时画着的大的那一份的标签（[`crate::Morph::grown_from`]）。
    pub origin: Option<Key>,
    /// 来了多久（秒），接着上一份的从那一份来算起；早就在的是无穷大。
    pub age: f64,
    /// 这一趟飞多快。
    pub pace: SpringParams,
    /// 大的那一份换走了，正飞回自己的地方（[`Widget::recall`]）。
    pub homeward: bool,
    /// 子控件从排好的地方挪多少（物理像素）。
    pub shift: (i32, i32),
    pub sizing: Sizing,
}

/// [`crate::morph`] 一路上多大。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sizing {
    /// 从原来的大小一路变过来（图标）。
    Grows,
    /// 一出发就是新的大小（字）。
    Kept,
}

/// 绘制时控件拿到的。
pub struct PaintCx<'a> {
    pub text: &'a mut TextSystem,
    pub theme: &'a Theme,
    pub scale: f32,
    /// 这个控件垫在什么底上（[`Widget::ground`]）。
    pub ground: Color,
    /// 它底下还露着别的（[`LayoutCx::lay_over`]、[`Widget::floats`]）。
    pub(crate) laid_over: bool,
    /// 它是滚动区：在哪里自己清底（[`Tree::own_ground`]）。
    pub(crate) own_ground: Rect,
    /// 垫在最底下的几种底。
    pub(crate) grounds: Grounds,
    /// 透明的地方透得出后面（[`tondo::WindowState::composited`]）。
    pub(crate) composited: bool,
    /// 这个控件的范围（物理像素，已对齐到整像素）。
    pub bounds: Rect,
    pub(crate) underglow: Underglow,
    /// 它是玻璃，画布上糊好的那一份还能用。
    pub(crate) keeps_glass: bool,
}

impl PaintCx<'_> {
    pub fn px(&self, logical: f32) -> f32 {
        logical * self.scale
    }

    /// [`Overflow::Scroll`] 的控件先把自己清成垫着的底，重画就能从它画起，不画它后面的。底下还露着别的（正在淡掉的
    /// 旧内容，[`LayoutCx::lay_over`]；滑到悬浮的侧栏底下的）时不清，圆角弯着的地方也不清（[`Widget::straight_part`]）。
    pub(crate) fn lay_ground(&self, painter: &mut Painter) {
        painter.clear(self.own_ground, self.ground);
    }

    /// `area`（圆角 `radius`，物理像素）是一块玻璃 `frost`：底下的变了才重新糊。
    pub(crate) fn lay_glass(&self, painter: &mut Painter, area: Rect, radius: f32, frost: Frost) {
        match self.keeps_glass {
            true => painter.blur_again(area, radius, frost),
            false => painter.blur_behind(area, radius, frost),
        }
    }

    /// 在垫着的底上放一层 `layer`（选中的淡底）：整块换成叠好的颜色。滑动时两块叠在一起、垫在下面的条纹和悬停底，
    /// 都不会让它更深。
    pub(crate) fn lay(&self, painter: &mut Painter, rect: Rect, radius: f32, layer: Color) {
        painter.replace_rounded_rect(rect, radius, layer.laid_on(self.ground));
    }

    /// 悬停底归窗口那一块管（[`crate::glow`]）：给了 [`Widget::hover_spot`] 的控件不画自己的悬停底。
    /// 浮层、弹出面里的照旧自己画。
    pub fn glow_covers_hover(&self) -> bool {
        matches!(self.underglow, Underglow::Window(_))
    }

    /// `corner` 这一档画在自己的范围上是多大（物理像素）：[`Corner::Round`] 是短边的一半。
    pub fn corner(&self, corner: Corner) -> f32 {
        let half = self.bounds.width.min(self.bounds.height) as f32 / 2.0;
        self.px(self.theme.radius.of(corner)).min(half)
    }

    /// 带底色的控件画完自己的底（圆角是 `corner`）接着调：窗口那一块悬停底画在这上面、内容底下，只画在底里面。
    /// 圆角外面露出来的是后面的底，后面那层已经画过悬停底，再画一遍角上就深一块（圆头像变成方的）。
    pub fn paint_glow(&self, painter: &mut Painter, corner: Corner) {
        if let Underglow::Window(Some(look)) = self.underglow {
            painter.rounded(self.bounds, self.corner(corner), |painter| {
                look.paint(painter, self.bounds, self.theme, 1.0);
            });
        }
    }

    /// 同 [`Self::paint_glow`]，底是方的一块 `area`。
    pub(crate) fn paint_glow_in(&self, painter: &mut Painter, area: Rect) {
        if let Underglow::Window(Some(look)) = self.underglow {
            look.paint(painter, area, self.theme, 1.0);
        }
    }

    /// [`Self::lay_ground`] 清底时盖掉的悬停底在 `area` 里补上。没清的地方，垫底的那个已经画着，再画一遍就深了。
    pub(crate) fn restore_glow(&self, painter: &mut Painter, area: Rect) {
        self.paint_glow_in(painter, area.intersect(self.own_ground));
    }
}
