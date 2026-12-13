use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{Axis, Canvas, Damage, FrameStyle, PaintTarget, Preedit, Rect};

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
    /// 窗口管理器要关这个窗口（标题栏的叉、快捷键）：关不关由应用定，关了就不再在
    /// [`Application::windows`] 里报它。
    CloseRequested,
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

/// 用什么画。环境变量 `TONDO_RENDERER=gpu|cpu` 盖过应用说的（排查用）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rendering {
    /// CPU 画，只重画变了的块：省电、不唤醒显卡、占用小。
    #[default]
    Cpu,
    /// 显卡画（用强的那块，有独显就是独显）：4K 以上的大窗口、CPU 弱显卡强的机器上快。显卡用不了时
    /// 退回 CPU。
    Gpu,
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
    /// 退出整个程序（不是关哪个窗口：关窗口是应用不再报它）。
    pub quit: bool,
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

/// 别的线程叫醒平台的办法：平台开始跑时给应用一个，应用的后台活干完了调它，平台醒来调
/// [`Application::woken`]。调几次都行，连着的几次平台只醒一次；只是写一下，不阻塞。
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// 窗口的编号，应用定：同一个编号就是同一个窗口。
pub type WindowId = u64;

/// 只有一个窗口的程序那个窗口的编号。
pub const MAIN_WINDOW: WindowId = 0;

/// 应用要开着的一个窗口：平台照着建、收、改标题。尺寸是逻辑像素。
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: WindowId,
    pub title: String,
    /// 一开始多大（窗口管理器另有安排时听它的）。
    pub size: (u32, u32),
    /// 最小多大。
    pub min_size: (u32, u32),
    /// 窗口底下是什么样。不是 [`Backdrop::Opaque`] 时，画布里的透明度会原样交给合成器，应用要用
    /// [`crate::Painter::clear`] 画窗口底。
    pub backdrop: Backdrop,
}

impl Window {
    pub fn new(id: WindowId, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            size: (1180, 760),
            min_size: (640, 420),
            backdrop: Backdrop::Opaque,
        }
    }

    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.size = (width, height);
        self
    }

    pub fn min_size(mut self, width: u32, height: u32) -> Self {
        self.min_size = (width, height);
        self
    }

    pub fn backdrop(mut self, backdrop: Backdrop) -> Self {
        self.backdrop = backdrop;
        self
    }
}

/// 平台和应用之间的全部接口。平台把系统事件翻译成 [`InputEvent`]，交给它落在的那个窗口，在该画的时候
/// 调用 [`Application::paint`]，再把应用报告变了的区域交给系统。
///
/// 平台每次交完输入、画完一帧、被叫醒以后调一次 [`Application::windows`]，照着建、收窗口；各窗口的方法
/// 只拿它报过、还没收的编号来调。
pub trait Application {
    /// 现在该开着哪些窗口。平台建新的、收不报的、改了的标题跟着改；一个都不报了平台退出。
    fn windows(&mut self) -> Vec<Window>;

    /// 窗口尺寸或缩放变了。之后的第一帧要整帧重画。
    fn configure(&mut self, window: WindowId, size: Size, scale: f64);

    /// 平台开始跑时给一次：别的线程用它叫醒平台（见 [`Waker`]）。
    fn set_waker(&mut self, _waker: Waker) {}

    /// 别的线程叫醒了平台：应用把交来的事做完。
    fn woken(&mut self) {}

    fn input(&mut self, window: WindowId, event: InputEvent, requests: &mut WindowRequests);

    /// 有动画在走、或者有改动还没画出来。为假时平台一帧都不画，空闲时不醒。
    fn wants_frame(&self, window: WindowId) -> bool;

    /// 推进动画，把变了的区域画进 `canvas`（CPU 的画布或者显卡上的），并把画面上变了的每一块记进 `damage`。
    fn paint(
        &mut self,
        window: WindowId,
        frame: FrameContext,
        canvas: &mut dyn PaintTarget,
        damage: &mut Damage,
    );

    /// 聚焦的输入框里光标的位置（物理像素），输入法候选框贴着它放；没有聚焦的输入框时为 `None`，
    /// 平台据此关掉输入法。
    fn text_cursor(&self, window: WindowId) -> Option<Rect>;

    fn pointer_shape(&self, window: WindowId) -> PointerShape;

    /// 没有输入、没有动画时，最早要在什么时候醒来画（悬停提示该出来、通知该消失）。
    /// 到点时平台画一帧，不管 [`Application::wants_frame`]；应用在 [`Application::paint`]
    /// 里按 [`FrameContext::now`] 处理到点的事。
    fn next_wakeup(&self, window: WindowId) -> Option<Instant>;

    /// 现在要用什么画。平台每次画之前看一眼，变了就给窗口、弹出面都换上新的画布（[`PaintTarget::fresh`]）。
    fn rendering(&self) -> Rendering {
        Rendering::Cpu
    }

    /// 窗口外框（程序自己画阴影、边框、圆角时）的颜色和圆角，跟着应用的配色走。
    fn frame_style(&self) -> FrameStyle {
        FrameStyle::default()
    }

    /// 窗口 `window` 现在开着的弹出面排成一串：每块的父面是前一块（抓着输入的弹出面只能这样叠，
    /// 也只能从最上面一块收）。平台照着建、收；排版、动画都在 [`Application::paint`] 里，之后再逐个
    /// [`Application::paint_popup`]。
    fn popups(&self, _window: WindowId) -> Vec<Popup> {
        Vec::new()
    }

    /// 窗口 `window` 给读屏软件的整棵树。读屏软件连上时平台要一次，之后用
    /// [`Application::accessibility_update`] 跟上。
    fn accessibility_tree(&mut self, window: WindowId) -> accesskit::TreeUpdate;

    /// 上次给了树以后窗口 `window` 里读屏软件看得见的（控件、文字、焦点、选中）变了的话，给新的树；
    /// 没变是 `None`。只在读屏软件连着时问：没连时一点不多做。
    fn accessibility_update(&mut self, window: WindowId) -> Option<accesskit::TreeUpdate>;

    /// 读屏软件要窗口 `window` 里做的事（按按钮、选中、聚焦）。
    fn accessibility_action(&mut self, window: WindowId, request: accesskit::ActionRequest);

    /// 把窗口 `window` 的弹出面 `id` 变了的区域画进它自己的画布（[`Popup::size`] 那么大）。画布是新的
    /// （刚建、换了大小）时应用要整面画：应用按尺寸认得出。
    fn paint_popup(
        &mut self,
        _window: WindowId,
        _id: u64,
        _canvas: &mut dyn PaintTarget,
        _damage: &mut Damage,
    ) {
    }
}
