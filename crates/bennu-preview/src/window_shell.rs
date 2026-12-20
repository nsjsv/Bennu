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



/// 顶栏高度：32 高的控件上下各留 8。
pub const HEADER_BAR_HEIGHT: f32 = 48.0;

#[cfg(test)]
mod tests {

}
