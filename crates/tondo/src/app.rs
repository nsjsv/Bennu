use std::time::{Duration, Instant};

use crate::{Axis, Canvas, Damage, FrameStyle, Preedit, Rect};

/// 物理像素下的尺寸。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollDelta {
    /// 滚轮转了几格，正数往下（横着的往右）。高精度滚轮会给出小数格。
    Steps(f64),
    /// 触控板上手指拖动的距离（物理像素），正数往下（横着的往右）。
    Pixels(f64),
    /// 手指离开触控板：接下来按松手时的速度惯性滑行。
    Released,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
}

/// 有名字的键。打字用的键是 `Other`，打出的字在 [`KeyInput::text`] 里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Enter,
    Escape,
    Tab,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    /// 这一下打出的文字。按着 Ctrl 时是这个键本来的字（Ctrl+C 是「c」，不是控制字符），快捷键
    /// 按它认；要不要当打字插进去由收的人看修饰键定。控制字符（回车、Esc）不在这里。
    pub text: Option<String>,
    pub modifiers: Modifiers,
}

/// 输入法的一次更新。同一批里按这个顺序到：先删、再上屏、最后换拼写。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeInput {
    DeleteSurrounding {
        before: usize,
        after: usize,
    },
    Commit(String),
    /// 新的拼写；`None` 表示清掉。
    Preedit(Option<Preedit>),
}

/// 剪贴板、拖放里交换的东西。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transfer {
    Text(String),
    /// 文件，`file://` 开头的地址（从文件管理器拖进来、拖出去）。
    Files(Vec<String>),
    /// 图片，原样的编码数据（截图、别的程序里复制的图）。`mime` 是格式：`image/png` 等。
    Image {
        mime: String,
        bytes: Vec<u8>,
    },
}

/// 剪贴板、拖放里的东西有哪几种：拖进来的有哪几种（放下以前只知道种类，不知道内容），粘贴、接住
/// 拖进来的东西时要哪几种（对方给了好几种时，在要的里面按文件、图片、文字的先后挑一种）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransferKinds {
    pub text: bool,
    pub files: bool,
    pub image: bool,
}

/// 坐标都是窗口内的物理像素。
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    PointerMoved {
        x: f64,
        y: f64,
    },
    PointerLeft,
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
    /// 滚轮、触控板滚了一个方向：两个方向一起滑的触控板报两个。
    Scroll {
        x: f64,
        y: f64,
        axis: Axis,
        delta: ScrollDelta,
    },
    Key(KeyInput),
    /// 按着的 Ctrl、Shift 这些变了。指针事件不带它们，点的时候要看（Ctrl 点多选）的控件从这里读。
    Modifiers(Modifiers),
    Ime(ImeInput),
    KeyboardFocus(bool),
    /// 应用要的剪贴板里的东西（[`WindowRequests::paste`]）到了。
    Pasted(Transfer),
    /// 别的程序拖着东西进了窗口、在窗口里挪：应用在 [`WindowRequests::accept_drop`] 里说这里
    /// 能不能放。
    DragEntered {
        x: f64,
        y: f64,
        offered: TransferKinds,
    },
    DragMoved {
        x: f64,
        y: f64,
    },
    DragLeft,
    /// 放下了，内容已经读出来。
    Dropped {
        x: f64,
        y: f64,
        transfer: Transfer,
    },
    /// 指针到了哪个面上：`None` 是窗口，`Some` 是这个编号的弹出面（[`Popup::id`]）。之后的指针
    /// 坐标都按这个面算。
    PointerSurface(Option<u64>),
    /// 合成器把弹出面收掉了（用户点了别的程序）：它和它上面的子菜单都没了。
    PopupClosed(u64),
    /// 合成器把弹出面摆好了（放不下时会翻过去、挪开）：菜单本身的左上角在父面上的哪里，和
    /// [`Popup::anchor`] 同一套坐标。
    PopupPlaced {
        id: u64,
        x: i32,
        y: i32,
    },
    /// 弹出面在缩放和窗口不同的屏上（窗口跨着两块屏，菜单弹到另一块上）：按这个缩放画它。
    PopupScaled {
        id: u64,
        scale: f64,
    },
}

/// 弹出面贴在锚点哪一边。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupSide {
    /// 下面（下拉菜单、右键菜单），放不下翻到上面。
    Below,
    /// 右边（子菜单），放不下翻到左边。
    Beside,
}

/// 一块弹出的面（菜单）：自己一块表面，能超出窗口。坐标、尺寸都是物理像素。
#[derive(Clone, Debug, PartialEq)]
pub struct Popup {
    /// 应用给的编号；同一个编号的面在它存在期间不变，变了就是新的一块。
    pub id: u64,
    /// 贴着哪个面弹：`None` 是窗口，`Some` 是另一个弹出面（子菜单）。
    pub parent: Option<u64>,
    /// 贴着父面上的这一块（父面的坐标）。
    pub anchor: Rect,
    pub side: PopupSide,
    /// 离锚点再错开多少（翻过去时跟着翻）。
    pub offset: (i32, i32),
    /// 整块表面多大，含四周画影子的一圈。按整数个逻辑像素取：`size` = 逻辑尺寸 × 缩放、四舍五入。
    pub size: Size,
    /// 菜单本身在表面上的那一块：合成器按它摆位置，只有它收指针。
    pub body: Rect,
    /// 按多大的缩放画：`size`、`body` 按它算，`anchor`、`offset` 按父面的缩放算。
    pub scale: f64,
    /// 收起中：还在淡出，指针穿过去落到底下的面上。收起中的不会再开回来，淡完就不报了。
    pub closing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerShape {
    Default,
    Text,
    Pointer,
    /// 左右拖着改宽（列宽、左右分开的两块）。
    ColumnResize,
    /// 上下拖着改高（上下分开的两块）。
    RowResize,
}

/// 窗口底下是什么样：不透明，还是透出后面的桌面（再请合成器把后面模糊掉）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Opaque,
    Translucent,
    /// 半透明，并请合成器把窗口后面的东西模糊掉（合成器不支持时就只是半透明）。
    Blurred,
}

/// 拖出去的东西。
pub struct Drag {
    pub transfer: Transfer,
    /// 跟着指针走的图。
    pub image: Option<DragImage>,
}

/// 拖着走的图：按窗口的缩放画好，`grip` 是图上对着指针的那一点（物理像素）。
pub struct DragImage {
    pub canvas: Canvas,
    pub grip: (i32, i32),
}

/// 应用处理输入时要窗口去做的事。
#[derive(Default)]
pub struct WindowRequests {
    /// 按住标题栏拖窗口：交给窗口管理器拖。
    pub begin_move: bool,
    pub close: bool,
    /// 放进剪贴板（复制、剪切）。
    pub copy: Option<Transfer>,
    /// 读剪贴板（粘贴），要哪几种；读到了以 [`InputEvent::Pasted`] 交回来。
    pub paste: Option<TransferKinds>,
    /// 把这些东西拖出去：只在按下指针以后的移动事件里有用。
    pub drag: Option<Drag>,
    /// 处理 [`InputEvent::DragEntered`]、[`InputEvent::DragMoved`] 时：拖着的东西停在这里能放，
    /// 要哪几种。
    pub accept_drop: Option<TransferKinds>,
}

#[derive(Clone, Copy, Debug)]
pub struct FrameContext {
    pub now: Instant,
    /// 上一帧从开始画到交给系统花的时间。
    pub previous_frame: Duration,
}

/// 平台和应用之间的全部接口。平台把系统事件翻译成 [`InputEvent`]，在该画的时候调用
/// [`Application::paint`]，再把应用报告变了的区域交给系统。
pub trait Application {
    /// 窗口尺寸或缩放变了。之后的第一帧要整帧重画。
    fn configure(&mut self, size: Size, scale: f64);

    fn input(&mut self, event: InputEvent, requests: &mut WindowRequests);

    /// 有动画在走、或者有改动还没画出来。为假时平台一帧都不画，空闲时不醒。
    fn wants_frame(&self) -> bool;

    /// 推进动画，把变了的区域画进 `canvas`，并把画面上变了的每一块记进 `damage`。
    fn paint(&mut self, frame: FrameContext, canvas: &mut Canvas, damage: &mut Damage);

    /// 聚焦的输入框里光标的位置（物理像素），输入法候选框贴着它放；没有聚焦的输入框时为 `None`，
    /// 平台据此关掉输入法。
    fn text_cursor(&self) -> Option<Rect>;

    fn pointer_shape(&self) -> PointerShape;

    /// 没有输入、没有动画时，最早要在什么时候醒来画（悬停提示该出来、通知该消失）。
    /// 到点时平台画一帧，不管 [`Application::wants_frame`]；应用在 [`Application::paint`]
    /// 里按 [`FrameContext::now`] 处理到点的事。
    fn next_wakeup(&self) -> Option<Instant>;

    /// 窗口底下是什么样。不是 [`Backdrop::Opaque`] 时，画布里的透明度会原样交给合成器，
    /// 应用要用 [`crate::Painter::clear`] 画窗口底。
    fn backdrop(&self) -> Backdrop {
        Backdrop::Opaque
    }

    /// 窗口外框（程序自己画阴影、边框、圆角时）的颜色和圆角，跟着应用的配色走。
    fn frame_style(&self) -> FrameStyle {
        FrameStyle::default()
    }

    /// 现在开着的弹出面排成一串：每块的父面是前一块（抓着输入的弹出面只能这样叠，也只能从最上面
    /// 一块收）。平台照着建、收；排版、动画都在 [`Application::paint`] 里，之后再逐个
    /// [`Application::paint_popup`]。
    fn popups(&self) -> Vec<Popup> {
        Vec::new()
    }

    /// 把弹出面 `id` 变了的区域画进它自己的画布（[`Popup::size`] 那么大）。画布是新的（刚建、换了
    /// 大小）时应用要整面画：应用按尺寸认得出。
    fn paint_popup(&mut self, _id: u64, _canvas: &mut Canvas, _damage: &mut Damage) {}
}
