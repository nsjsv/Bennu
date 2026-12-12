use std::time::{Duration, Instant};

use crate::{Canvas, Damage, FrameStyle, Preedit, Rect};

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
    /// 滚轮转了几格，正数往下。高精度滚轮会给出小数格。
    Steps(f64),
    /// 触控板上手指拖动的距离（物理像素），正数往下。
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
    /// 这一下打出的文字；控制字符已滤掉。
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
    Scroll {
        x: f64,
        y: f64,
        delta: ScrollDelta,
    },
    Key(KeyInput),
    Ime(ImeInput),
    KeyboardFocus(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerShape {
    Default,
    Text,
    Pointer,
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

/// 应用处理输入时要窗口去做的事。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowRequests {
    /// 按住标题栏拖窗口：交给窗口管理器拖。
    pub begin_move: bool,
    pub close: bool,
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
}
