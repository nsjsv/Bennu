//! 主程序与 portal 共享的样式词汇：文本/边框/阴影颜色助手、surface 与
//! primary 动作按钮、行悬停/选中态、滚动条命中区样式、图标着色、导航输入框。
//! 这里只允许通过 `crate::ui_colors` 读取语义角色，禁止固定 RGB 分支。

use iced::{Color, Theme};

use crate::{ui_colors};

pub fn subtle_border_color(theme: &Theme) -> Color {
    ui_colors(theme).outline_variant
}

// ---------------------------------------------------------------------------
// 地址栏样式组：主程序地址栏与 portal FileChooser 地址栏共用同一份视觉。
// 值自主程序 app-ui 原样搬移，一个数值都不许漂移。
// ---------------------------------------------------------------------------


