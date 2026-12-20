//! 主程序与 portal 共享的样式词汇：文本/边框/阴影颜色助手、surface 与
//! primary 动作按钮、行悬停/选中态、滚动条命中区样式、图标着色、导航输入框。
//! 这里只允许通过 `crate::ui_colors` 读取语义角色，禁止固定 RGB 分支。

use iced::widget::{button, container};
use iced::{Background, Border, Color, Shadow, Theme, Vector};

use crate::{ui_colors, AppearanceMode};

/// 滚动条命中区宽度：原生 Scrollable 的透明轨道，点击和拖动都落在这里；
/// 常驻细线与展开后的滑块都画在这条区域内（见 `scrollbar` 模块）。
pub const SCROLLBAR_HIT_WIDTH: f32 = 14.0;

pub(crate) fn base_text_color(theme: &Theme) -> Color {
    ui_colors(theme).on_surface
}

pub fn muted_text_color(theme: &Theme) -> Color {
    ui_colors(theme).on_surface_variant
}

pub(crate) fn elevation_shadow_color(theme: &Theme, alpha: f32) -> Color {
    let colors = ui_colors(theme);
    Color {
        a: alpha,
        ..match colors.mode {
            AppearanceMode::Light => colors.on_background,
            AppearanceMode::Dark => colors.background,
        }
    }
}

pub fn subtle_border_color(theme: &Theme) -> Color {
    ui_colors(theme).outline_variant
}

pub fn button_surface_color(theme: &Theme) -> Color {
    ui_colors(theme).surface_container
}

pub(crate) fn button_hover_surface_color(theme: &Theme) -> Color {
    ui_colors(theme).surface_container_high
}

pub(crate) fn button_pressed_surface_color(theme: &Theme) -> Color {
    ui_colors(theme).surface_container_highest
}

/// 应用内容底：窗口级背景色 + 默认正文色。自 app-ui appearance.rs
/// 下沉（预览面板 surface 消费）；app-ui re-export 维持调用路径。
pub fn app_content_style(theme: &Theme) -> container::Style {
    let colors = ui_colors(theme);
    container::Style {
        background: Some(Background::Color(colors.background)),
        text_color: Some(colors.on_background),
        ..container::Style::default()
    }
}

/// 右键菜单、下拉、工具提示这类浮在内容上的小层：浅浅一层的底、细边、圆角，再加一层
/// 淡阴影，压在什么背景上都看得出边。底色不用更亮的浮起层：深色下那层和悬停一样亮，
/// 菜单行悬停会看不出来。
pub fn context_menu_style(theme: &Theme) -> container::Style {
    let colors = ui_colors(theme);
    container::Style {
        background: Some(Background::Color(colors.surface_container_low)),
        text_color: Some(colors.on_surface),
        border: Border {
            color: subtle_border_color(theme),
            width: 1.0,
            radius: 10.0.into(),
        },
        shadow: Shadow {
            color: elevation_shadow_color(theme, 0.12),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 16.0,
        },
        ..container::Style::default()
    }
}

pub fn context_menu_item_button_style() -> fn(&Theme, button::Status) -> button::Style {
    context_menu_item_button_style_for_status
}

fn context_menu_item_button_style_for_status(
    theme: &Theme,
    status: button::Status,
) -> button::Style {
    let background = match status {
        button::Status::Hovered => Some(Background::Color(button_hover_surface_color(theme))),
        button::Status::Pressed => Some(Background::Color(button_pressed_surface_color(theme))),
        button::Status::Active | button::Status::Disabled => None,
    };

    button::Style {
        background,
        text_color: if matches!(status, button::Status::Disabled) {
            muted_text_color(theme)
        } else {
            base_text_color(theme)
        },
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

// ---------------------------------------------------------------------------
// 地址栏样式组：主程序地址栏与 portal FileChooser 地址栏共用同一份视觉。
// 值自主程序 app-ui 原样搬移，一个数值都不许漂移。
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {

}

