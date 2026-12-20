//! 窗口外壳：全部窗口（主窗口、设置、属性、传输、LocalSend、预览、portal 对话框）
//! 只从这里的两种骨架里选一种——只有一块内容的 [`single_window`]，侧栏 + 内容的
//! [`split_window`]。标题和窗口按钮都在窗口自己的顶栏里，不用系统标题栏。
//!
//! 窗口按钮的位置只在这里决定：靠左的按钮放在最左那条顶栏的最前面，靠右的放在
//! 最右那条顶栏的最后面。调用方不自己拼按钮。窗口管理（按钮、拖动、缩放的消息）
//! 属于宿主进程，经 [`WindowShell`] 注入。

mod hold_drag;
mod title_drag;
mod window_corners;

use iced::{window, Element, Length};

use bennu_theme::window_controls::{
    SidebarStyle, WindowControlKind, WindowControlsConfig, WindowFrameState,
};

/// 顶栏高度：32 高的控件上下各留 8。
pub const HEADER_BAR_HEIGHT: f32 = 48.0;

/// 宿主注入的窗口管理：按钮配置与最大化状态，以及按钮、顶栏、边缘发出的消息。
pub struct WindowShell<'a, Message> {
    pub config: &'a WindowControlsConfig,
    pub sidebar_style: SidebarStyle,
    pub window: window::Id,
    pub frame_state: WindowFrameState,
    pub on_control: Box<dyn Fn(WindowControlKind, window::Id) -> Message + 'a>,
    /// 按下顶栏空白处：宿主发起原生拖动。
    pub title_drag: Message,
    /// 双击顶栏空白处：宿主切换最大化。
    pub title_double_click: Message,
    /// 按下窗口边缘 / 拐角：宿主发起原生缩放。
    pub on_resize: Box<dyn Fn(window::Direction) -> Message + 'a>,
}

/// 窗口内容里剩下的空白当拖窗口的把手（侧栏列表下面）：和顶栏空白处一样，按下拖、快速第二下
/// 最大化。它占满剩下的地方；只放在不接按下的空白里，不能垫在列表下面（行不接按下，会被它抢走）。
pub fn window_handle<'a, Message: Clone + 'a>(
    shell: &WindowShell<'a, Message>,
) -> Element<'a, Message> {
    title_drag::title_drag_surface(
        Length::Fill,
        shell.title_drag.clone(),
        shell.title_double_click.clone(),
    )
}

#[cfg(test)]
mod tests {

}
