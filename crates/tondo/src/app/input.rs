//! 窗口收到的：按键、指针、输入法，和剪贴板、拖放交换的东西。

use std::fmt;
use std::sync::Arc;

use crate::{Axis, FileAddresses, Preedit};

use super::{Parent, WindowState};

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
