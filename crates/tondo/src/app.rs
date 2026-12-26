use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{
    Axis, Canvas, Color, Damage, FileAddresses, FrameStyle, Image, PaintTarget, Preedit, Rect,
};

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
    /// 侧面的两颗：后退、前进。
    Back,
    Forward,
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
    Insert,
    Delete,
    Enter,
    Escape,
    Tab,
    /// F1、F2……（F2 改名、F11 全屏）。
    Function(u8),
    /// 菜单键（空格键右边那个，开右键菜单）。
    Menu,
    /// 有些键盘上单独的复制、剪切、粘贴键。
    Copy,
    Cut,
    Paste,
    /// 单按一下 Ctrl、Shift、Alt、Super 这些：组合键的开头，录快捷键时不算一个键。
    Modifier,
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
    Files(FileAddresses),
    /// 只有本程序打得开的文件（压缩包里的、要授权才读得到的）：自己窗口里接住时就是 [`Transfer::Files`]，别的程序
    /// 看不出拖的是什么。只用来放出去。
    OwnFiles(FileAddresses),
    /// 不是文件的地址：从浏览器拖来的网址。只从拖放里来。
    Links(Vec<String>),
    /// 图片，原样的编码数据（截图、别的程序里复制的图、从浏览器拖来的图）。`mime` 是格式：`image/png` 等；
    /// `name` 是对方给它起的文件名（浏览器拖原图时给）。
    Image {
        mime: String,
        bytes: Vec<u8>,
        name: Option<String>,
    },
    /// 应用自己写的几种格式：同一批东西给不同的程序各有各的写法，比如复制文件时带着是复制还是剪切。只用来
    /// 放出去。
    Formats(Formats),
}

/// [`Transfer::Formats`]：有哪几种，哪种被要了才写哪种（复制几万个文件时，没人要的不先写好）。写的时候可能在
/// 别的线程上。
#[derive(Clone)]
pub struct Formats {
    mimes: Vec<String>,
    write: Arc<dyn Fn(&str) -> Vec<u8> + Send + Sync>,
}

impl Formats {
    /// `write` 只收 `mimes` 里的。
    pub fn new(
        mimes: Vec<String>,
        write: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static,
    ) -> Self {
        Self {
            mimes,
            write: Arc::new(write),
        }
    }

    pub fn mimes(&self) -> &[String] {
        &self.mimes
    }

    pub fn write(&self, mime: &str) -> Vec<u8> {
        (self.write)(mime)
    }
}

impl fmt::Debug for Formats {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.debug_tuple("Formats").field(&self.mimes).finish()
    }
}

/// 是同一份放出去的，不比内容：内容要写出来才有。
impl PartialEq for Formats {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.write, &other.write)
    }
}

impl Eq for Formats {}

/// 应用自己要放的：剪贴板（Ctrl+V 粘贴的），或者主选区（中键粘贴的）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardWrite {
    Clipboard(Transfer),
    Primary(String),
}

/// 剪贴板、拖放里的东西有哪几种：拖进来的有哪几种（放下以前只知道种类，不知道内容），粘贴、接住
/// 拖进来的东西时要哪几种（对方给了好几种时，在要的里面按文件、图片、网址、文字的先后挑一种）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransferKinds {
    pub text: bool,
    /// 拖进来的有地址列表时 `files`、`links` 都是真：里面是文件还是网址要放下了才读得到。
    pub files: bool,
    pub image: bool,
    pub links: bool,
}

impl TransferKinds {
    pub const NONE: Self = Self {
        text: false,
        files: false,
        image: false,
        links: false,
    };
    pub const TEXT: Self = Self {
        text: true,
        ..Self::NONE
    };
    pub const FILES: Self = Self {
        files: true,
        ..Self::NONE
    };
    /// 输入框收的：文件按地址插进去。
    pub const TEXT_AND_FILES: Self = Self {
        text: true,
        files: true,
        ..Self::NONE
    };
    pub const ANYTHING: Self = Self {
        text: true,
        files: true,
        image: true,
        links: true,
    };

    /// 要的（`self`）里面，对方给的 `offered` 里有没有一种。
    pub fn any_of(self, offered: Self) -> bool {
        (self.text && offered.text)
            || (self.files && offered.files)
            || (self.image && offered.image)
            || (self.links && offered.links)
    }
}

/// 放下的东西：读出来的内容，或者没收成。
pub type Dropped = Result<Transfer, DropFailure>;

/// 放下的东西为什么没收成。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropFailure {
    /// 给的格式都看过了，没有一种是要的：只收文件的地方放了网址，说是图片的认不出是图片。
    NothingWanted,
    /// 大得收不下。
    TooLarge,
    /// 对方没给成。
    Unreadable(String),
}

/// 放下的东西是谁拖来的：本程序自己拖出去、又放回自己窗口里的（同一个程序里挪），还是别的程序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragOrigin {
    ThisApp,
    OtherApp,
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
    /// 窗口管理器改了窗口的状态（最大化、全屏、是不是现在用着的、能做什么）。建好窗口后先来一次。
    WindowState(WindowState),
    /// 窗口管理器要关这个窗口（标题栏的叉、快捷键）：关不关由应用定，关了就不再在
    /// [`Application::windows`] 里报它。
    CloseRequested,
    /// 要导出的窗口（[`Window::export`]）导出了：别的连接拿这个当父窗口。窗口开着时只来一次。
    Exported(Parent),
    /// 应用要的剪贴板、主选区里的东西（[`WindowRequests::paste`]、[`WindowRequests::paste_primary`]）到了。
    Pasted(Transfer),
    /// 按格式名读的剪贴板（[`WindowRequests::paste_format`]）到了：挑中的格式和原样的字节；剪贴板里
    /// 一种都没有是 `Ok(None)`，读不成是 `Err`。
    ClipboardFormat(Result<Option<(String, Vec<u8>)>, String>),
    /// 别的程序拖着东西进了窗口、在窗口里挪：应用在 [`WindowRequests::accept_drop`] 里说这里
    /// 能不能放。
    DragEntered {
        x: f64,
        y: f64,
        offered: TransferKinds,
        origin: DragOrigin,
    },
    DragMoved {
        x: f64,
        y: f64,
    },
    DragLeft,
    /// 放下了，内容已经读出来（或者没收成）。
    Dropped {
        x: f64,
        y: f64,
        transfer: Dropped,
        origin: DragOrigin,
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
    /// 应用给的编号：同一个编号一直是同一块面，锚点、大小变了平台在原地改。挂在哪个面上不会变。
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

/// 指针的样子：CSS 的那一整套，光标主题、合成器（cursor-shape-v1）都按这套名字找。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerShape {
    Default,
    /// 能点（按钮、列表项）：是手形还是箭头，用户能选的界面自己换。
    Pointer,
    /// 真的链接：和网页里一样总是手形。
    Link,
    Text,
    VerticalText,
    /// 有右键菜单。
    ContextMenu,
    Help,
    /// 忙，但还能点（后台在读目录）。
    Progress,
    /// 忙，点不了。
    Wait,
    /// 选表格的格子。
    Cell,
    Crosshair,
    /// 拖放时放下去是：建链接、复制、移动、放不了。
    Alias,
    Copy,
    Move,
    NoDrop,
    /// 这里不能做（禁用的控件上拖）。
    NotAllowed,
    /// 能抓着拖（平移放大了的图片）、抓着在拖。
    Grab,
    Grabbing,
    /// 往哪个方向都能滚（中键自动滚动）。
    AllScroll,
    /// 左右拖着改宽（列宽、左右分开的两块）。
    ColumnResize,
    /// 上下拖着改高（上下分开的两块）。
    RowResize,
    /// 拖一条边、一个角改大小（只能往外拖的那种）。
    ResizeNorth,
    ResizeEast,
    ResizeSouth,
    ResizeWest,
    ResizeNorthEast,
    ResizeNorthWest,
    ResizeSouthEast,
    ResizeSouthWest,
    /// 两头都能拖。
    ResizeEastWest,
    ResizeNorthSouth,
    ResizeNorthEastSouthWest,
    ResizeNorthWestSouthEast,
    ZoomIn,
    ZoomOut,
    /// 不显示光标：全屏看视频时鼠标停住不动，连控件一起藏起来。
    Hidden,
}

/// 窗口底下是什么样：不透明，还是透出后面的桌面（再请合成器把后面模糊掉）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Opaque,
    Translucent,
    /// 半透明，并请合成器把窗口后面的东西模糊掉；它不会模糊时不透明（[`Self::shown`]）。
    Blurred,
}

impl Backdrop {
    /// 窗口现在是 `state` 时真画成哪种。没有混合器时透明的地方是黑的，不透明。合成器不会模糊的，后面的字会清清楚楚透上来，和窗口自己的字叠在一起，
    /// 不如不透明。全屏时后面什么都没有，也不透明：全屏的视频能直接送屏。
    pub fn shown(self, state: WindowState) -> Self {
        match self {
            Self::Blurred if !state.can_blur => Self::Opaque,
            Self::Blurred | Self::Translucent if state.fullscreen || !state.composited => {
                Self::Opaque
            }
            Self::Opaque | Self::Translucent | Self::Blurred => self,
        }
    }
}

/// 用什么画。环境变量 `TONDO_RENDERER=gpu|cpu` 盖过应用说的（排查用）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rendering {
    /// CPU 画，只重画变了的块：省电、不唤醒显卡、占用小。
    #[default]
    Cpu,
    /// 显卡画：放视频、4K 以上的大窗口快。显卡在后台建，建好以前先用 CPU 画，用不了就一直用 CPU。哪一块照
    /// `WGPU_POWER_PREF`，没说就是强的那块（有独显就是独显）。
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

/// 窗口管理器给窗口的状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowState {
    pub maximized: bool,
    pub fullscreen: bool,
    /// 平铺着：大小由窗口管理器的布局定，不是用户拖出来的（X11 上不知道，总是假）。
    pub tiled: bool,
    /// 是现在用着的窗口：键盘在它（或它的弹出面）上。不是的时候自己画的标题栏画淡一点。
    pub active: bool,
    /// 窗口管理器做得了哪些（有的平铺的合成器没有最小化）：做不了的按钮不显示。
    pub can_maximize: bool,
    pub can_minimize: bool,
    pub can_fullscreen: bool,
    /// 右键标题栏能弹出窗口管理器的窗口菜单。
    pub has_menu: bool,
    /// 窗口、弹出面上透明的地方透出后面。没有混合器的 X 上不会，透明的是黑的。
    pub composited: bool,
    /// 合成器会把半透明的窗口后面模糊掉。
    pub can_blur: bool,
}

impl Default for WindowState {
    /// 窗口管理器说之前：没最大化、用着，能做的都当能做。
    fn default() -> Self {
        Self {
            maximized: false,
            fullscreen: false,
            tiled: false,
            active: true,
            can_maximize: true,
            can_minimize: true,
            can_fullscreen: true,
            has_menu: true,
            composited: true,
            can_blur: true,
        }
    }
}

/// 要窗口管理器对窗口做的事。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowAction {
    /// 按住标题栏拖窗口：交给窗口管理器拖。只在按着指针时有用。
    Move,
    Maximize,
    Unmaximize,
    Minimize,
    /// 窗口管理器的窗口菜单（右键标题栏），在窗口里这一点（物理像素）弹出。只在按下指针的事件里有用。
    ShowMenu {
        x: f64,
        y: f64,
    },
}

/// 应用处理输入时要窗口去做的事。
#[derive(Default)]
pub struct WindowRequests {
    /// 要窗口管理器做的（拖、最大化、最小化、全屏、窗口菜单）。
    pub window: Option<WindowAction>,
    /// 退出整个程序（不是关哪个窗口：关窗口是应用不再报它）。
    pub quit: bool,
    /// 放进剪贴板（复制、剪切）。
    pub copy: Option<Transfer>,
    /// 选好的字（拖着选完松开、Shift 加方向键、全选）：放进主选区，别处按中键就粘贴它。拖着选的半路不给：
    /// 每挪一下都换一次的话，每次都要经合成器、X 服务器一趟。不选了也留着，别处选了新的才换。
    pub primary: Option<String>,
    /// 读剪贴板（粘贴），要哪几种；读到了以 [`InputEvent::Pasted`] 交回来。
    pub paste: Option<TransferKinds>,
    /// 读主选区（中键粘贴），读到了同样以 [`InputEvent::Pasted`] 交回来。
    pub paste_primary: Option<TransferKinds>,
    /// 读剪贴板里这几个 MIME 里排在最前面、对方也给了的那一种，原样的字节；总以
    /// [`InputEvent::ClipboardFormat`] 回话。
    pub paste_format: Option<&'static [&'static str]>,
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

/// 托盘里的图标（状态栏、通知区里那个）：应用报着就显示，不报就收掉（[`Application::tray`]）。
#[derive(Clone, Debug, PartialEq)]
pub struct Tray {
    /// 图标主题里的名字（装好的程序自己的图标）。
    pub icon_name: String,
    /// 主题里找不到 `icon_name` 时画的（没装的程序）。
    pub icon: Option<Image>,
    pub title: String,
    /// 指针停在上面时的说明。
    pub tooltip: String,
    /// 要人注意（有新消息）：托盘可能让它闪一下、换个样子。
    pub attention: bool,
    /// 右键弹出的菜单。
    pub menu: Vec<TrayItem>,
}

/// 托盘菜单里的一项。
#[derive(Clone, Debug, PartialEq)]
pub enum TrayItem {
    /// 点了交回 [`TrayEvent::Menu`]`(id)`。
    Action {
        id: u32,
        label: String,
        enabled: bool,
    },
    /// 带勾的一项，点了交回 [`TrayEvent::Menu`]`(id)`，勾不勾由应用接着报。
    Check {
        id: u32,
        label: String,
        checked: bool,
    },
    Separator,
}

/// 托盘那边发生的事。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// 点了图标（多数托盘是左键）：一般是开、关主窗口。
    Activated,
    /// 点了菜单里编号是这个的一项。
    Menu(u32),
}

/// 系统设置里和界面有关的（桌面的设置门户给的，变了马上再给）。没说的是默认值。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemSettings {
    /// 系统偏好深色（`Some(true)`）、浅色，还是没说（`None`）。
    pub dark: Option<bool>,
    /// 系统的强调色。
    pub accent: Option<Color>,
    pub high_contrast: bool,
    /// 少动画：框架的弹簧直接到位，应用自己的动效也该省掉。
    pub reduced_motion: bool,
    /// 字放大多少倍（「大字体」「字体缩放」）：框架排字时乘上。
    pub text_scale: f32,
    /// 两下隔多久以内算连着点（双击、三击）。
    pub double_click: Duration,
    pub caret_blink: CaretBlink,
}

/// 输入框里的光标怎么闪（系统设置，有人嫌闪得晃眼会关掉）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaretBlink {
    pub enabled: bool,
    /// 一轮（亮、灭各一次）多久。
    pub cycle: Duration,
    /// 一直没动静时闪这么久就停在亮着，不再为它画。
    pub timeout: Duration,
}

impl Default for CaretBlink {
    fn default() -> Self {
        Self {
            enabled: true,
            cycle: Duration::from_millis(1200),
            timeout: Duration::from_secs(10),
        }
    }
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self {
            dark: None,
            accent: None,
            high_contrast: false,
            reduced_motion: false,
            text_scale: 1.0,
            double_click: Duration::from_millis(400),
            caret_blink: CaretBlink::default(),
        }
    }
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
    /// 挂在哪个窗口下面：窗口管理器把它放在父窗口上面、跟着父窗口，任务栏里不单列。
    pub parent: Option<Parent>,
    /// 模态（确认、文件选择这类要先处理完的）：开着时父窗口（[`Parent::Window`] 的话连同它上面的各层父窗口）
    /// 不收指针、按键，在父窗口上点一下把这个窗口提到前面；窗口管理器把它当父窗口的对话框。父窗口是别的程序的
    /// 时只告诉窗口管理器，挡不了别的程序的输入。
    pub modal: bool,
    /// 全屏。跟着应用的状态走（看视频按的全屏键、内容换了退出）：这里变了平台才让窗口管理器改；用户在
    /// 窗口管理器那边改的，从 [`InputEvent::WindowState`] 知道。
    pub fullscreen: bool,
    /// 最近一次要把窗口提到前面（再开一次程序时）：换成新的一次平台就提一次。程序自己启动时的令牌平台
    /// 自己用在第一个窗口上，不用放这里。
    pub activation: Option<Activation>,
    /// 最近一次要把开着的窗口改成多大（[`Self::size`] 只管一开始）：换成新的一次平台就改一次。窗口最大化、全屏、
    /// 平铺时窗口管理器定大小，这一次不改；比最小尺寸小的按最小尺寸。刚建的窗口带着它就按它开。
    pub resize: Option<Resize>,
    /// 开着不让屏幕变黑、不待机（看视频时），说明为什么：系统可能把它列出来给人看（「正在播放视频」）。Wayland 上
    /// 只在窗口看得见时管用。
    pub keep_awake: Option<String>,
    /// 窗口的图标（任务栏、切换窗口时）。装好的程序合成器按程序名（app id）从 .desktop 里找，用不着给；没装的
    /// 程序、X11 上给这个（不是正方形的居中放进正方形里）。
    pub icon: Option<Image>,
    /// 把这个窗口导出给别的连接（同一个程序的另一个界面线程、别的程序）当父窗口：建好后平台发一次
    /// [`InputEvent::Exported`]，带着别人用来挂在它下面的 [`Parent`]。Wayland 上是 xdg-foreign v2 的句柄，
    /// 合成器不支持时不发；X11 上是窗口号。
    pub export: bool,
}

/// 一次「把窗口提到前面、给它焦点」。每要提一次就建一个新的：平台认得出是新的一次，同一个只提一次。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activation {
    serial: u64,
    token: Option<String>,
}

impl Activation {
    /// `token` 是启动这一次的那边给的令牌：Wayland 的 `XDG_ACTIVATION_TOKEN`、X11 的 `DESKTOP_STARTUP_ID`
    /// （D-Bus 激活时在 platform-data 的 `activation-token`、`desktop-startup-id` 里）。窗口管理器凭它放行；
    /// 没有的话多半只让任务栏里的它闪一下（防抢焦点）。
    pub fn new(token: Option<String>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            token: token.filter(|token| !token.is_empty()),
        }
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }
}

/// 一次「把窗口改成这么大」（逻辑像素，不含外框）：预览窗口换了内容按内容定的大小。每要改一次就建一个新的：
/// 平台认得出是新的一次，同一个只改一次（用户拖过窗口以后再要同样的大小也改得回来）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resize {
    serial: u64,
    size: (u32, u32),
}

impl Resize {
    pub fn new(width: u32, height: u32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            size: (width, height),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }
}

/// 窗口所在的那块屏幕：多少物理像素、缩放多少倍（逻辑大小是两者相除）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub pixels: (u32, u32),
    pub scale: f64,
}

/// 父窗口。父窗口没开着、在别的显示协议上（Wayland 会话里给了 X 窗口号）时当独立窗口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parent {
    /// 这个程序自己的另一个窗口（设置、预览跟着主窗口）。
    Window(WindowId),
    /// 别的程序在 Wayland 上导出的窗口句柄（xdg-foreign v2）：文件选择门户请求里 `parent_window` 的
    /// `wayland:` 后面那段。
    Wayland(String),
    /// 别的程序的 X 窗口号：`parent_window` 的 `x11:` 后面那段。
    X11(u32),
}

impl Window {
    pub fn new(id: WindowId, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            size: (1180, 760),
            min_size: (640, 420),
            backdrop: Backdrop::Opaque,
            parent: None,
            modal: false,
            fullscreen: false,
            activation: None,
            resize: None,
            keep_awake: None,
            icon: None,
            export: false,
        }
    }

    /// 导出给别的连接当父窗口（[`Self::export`]）。
    pub fn export(mut self) -> Self {
        self.export = true;
        self
    }

    pub fn resize(mut self, resize: Resize) -> Self {
        self.resize = Some(resize);
        self
    }

    pub fn keep_awake(mut self, reason: impl Into<String>) -> Self {
        self.keep_awake = Some(reason.into());
        self
    }

    pub fn icon(mut self, icon: Image) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn activation(mut self, activation: Activation) -> Self {
        self.activation = Some(activation);
        self
    }

    pub fn fullscreen(mut self, fullscreen: bool) -> Self {
        self.fullscreen = fullscreen;
        self
    }

    pub fn parent(mut self, parent: Parent) -> Self {
        self.parent = Some(parent);
        self
    }

    pub fn modal(mut self) -> Self {
        self.modal = true;
        self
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
    /// 现在该开着哪些窗口。平台建新的、收不报的、改了的标题跟着改；一个都不报、也没有托盘图标
    /// （[`Application::tray`]）、也不在后台做事（[`Application::background_work`]）了平台退出。
    fn windows(&mut self) -> Vec<Window>;

    /// 窗口尺寸或缩放变了。之后的第一帧要整帧重画。
    fn configure(&mut self, window: WindowId, size: Size, scale: f64);

    /// 平台开始跑时给一次：别的线程用它叫醒平台（见 [`Waker`]）。
    fn set_waker(&mut self, _waker: Waker) {}

    /// 别的线程叫醒了平台：应用把交来的事做完。
    fn woken(&mut self) {}

    /// 不是哪次输入带出来的窗口请求（后台的活交回来以后应用要读剪贴板、开菜单）：平台每处理完一件事，
    /// 对每个窗口问一次。
    fn window_requests(&mut self, _window: WindowId, _requests: &mut WindowRequests) {}

    /// 托盘里要不要有图标、什么样：平台每处理完一件事看一眼，变了才告诉托盘。
    fn tray(&self) -> Option<Tray> {
        None
    }

    /// 托盘那边点了图标、点了菜单里的一项。
    fn tray_event(&mut self, _event: TrayEvent) {}

    /// 窗口都关了还在后台做事（关窗口时没做完的复制、移动）：这时不退出，做完了平台再看一眼就退。
    fn background_work(&self) -> bool {
        false
    }

    /// 要开的别的程序（「打开方式」、用默认程序打开），各一个编号：平台每处理完一件事看一眼，新的编号向窗口
    /// 管理器要一个激活令牌（带着最近一次输入，凭它认出是用户要开的），到了交给 [`Application::launch_token`]。
    /// 交了以后应用不再报这个编号。
    fn launches(&self) -> Vec<u64> {
        Vec::new()
    }

    /// 应用自己要放进剪贴板的（不是哪个控件在处理输入时要的：复制路径、复制收到的文字，后台的活做完时才
    /// 定下来）。平台每处理完一件事取一次，取走的应用就不再报。
    fn clipboard_writes(&mut self) -> Vec<ClipboardWrite> {
        Vec::new()
    }

    /// 编号 `id` 的令牌到了：开程序时放进它的环境变量 `XDG_ACTIVATION_TOKEN` 和 `DESKTOP_STARTUP_ID`（D-Bus
    /// 激活的放进 platform-data 的 `activation-token`、`desktop-startup-id`），新程序的窗口凭它拿到焦点、提到
    /// 前面。要不到（合成器不支持）是 `None`，照样开。
    fn launch_token(&mut self, _id: u64, _token: Option<String>) {}

    /// 窗口 `window` 在哪块屏幕上：刚放上去、挪到别的屏幕、屏幕换了分辨率或缩放时告诉一次。按屏幕定大小的
    /// （预览按屏幕开多大、原图按屏幕解多大）用它。平台不知道时不调。
    fn screen(&mut self, _window: WindowId, _screen: Screen) {}

    /// 系统设置读到了、变了（深浅、强调色、少动画、字体缩放、双击间隔）。读不到（没有设置门户）就不调，
    /// 一直是 [`SystemSettings::default`]。
    fn system_settings(&mut self, _settings: SystemSettings) {}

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

    /// 窗口 `window` 现在要用什么画，它的弹出面跟着它。平台每次画之前看一眼，变了就换上新的画布
    /// （[`PaintTarget::fresh`]）；没有窗口用显卡了就放开它。
    fn rendering(&self, _window: WindowId) -> Rendering {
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

#[cfg(test)]
mod tests {
    use super::Activation;

    #[test]
    fn each_activation_is_a_new_one_and_empty_tokens_are_none() {
        let first = Activation::new(Some("token".into()));
        let again = Activation::new(Some("token".into()));
        assert_ne!(first, again, "同一个令牌再要一次也是新的一次");
        assert_eq!(first.clone(), first);
        assert_eq!(Activation::new(Some(String::new())).token(), None);
        assert_eq!(first.token(), Some("token"));
    }
}
