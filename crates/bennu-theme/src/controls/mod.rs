//! 统一控件：全应用（含 portal）的按钮、输入框、下拉框、复选框、开关、
//! 分段选择、滑块、进度条、悬浮提示和提示气泡只在这里构造。
//!
//! 构造函数返回已设好样式、尺寸和内边距的 iced widget，调用方只挂行为
//! （`on_press`、`on_input`……）。iced 原始的输入类控件构造函数被仓库根
//! `clippy.toml` 禁用，绕过这里会在 clippy 报错。
//! 颜色只从 `ui_colors` 角色派生，配色重算后控件自动跟随。

mod buttons;
mod dropdown;
mod escape;
mod feedback;
mod fields;
mod hint;
mod primary_selection;
#[cfg(test)]
mod primary_selection_tests;
mod selectable_text;
mod spinner;
mod toggles;

pub use buttons::icon_button;
pub use feedback::slider;
pub use fields::{dropdown, text_area, TextField};
pub use hint::tooltip;
pub use spinner::spinner;
pub use toggles::{segmented_choice_row, switch};

use iced::{Color, Theme};

use crate::{ui_colors, AppearanceMode};

/// 前景色按透明度叠在任何底色上：按钮、输入框底色不依赖它所在的卡片或窗口底色。
pub(crate) fn foreground_tint(theme: &Theme, alpha: f32) -> Color {
    Color {
        a: alpha,
        ..ui_colors(theme).on_surface
    }
}

/// 比底槽更“抬起”的面（分段选择的选中块）：浅色主题用最白的面；深色主题里
/// 越亮越靠前，所以叠一层更浓的前景色，而不是取某个固定的面色（可能比底槽还暗）。
fn raised_surface(theme: &Theme) -> Color {
    let colors = ui_colors(theme);
    match colors.mode {
        AppearanceMode::Light => colors.surface_container_lowest,
        AppearanceMode::Dark => foreground_tint(theme, 0.16),
    }
}

/// 开关关闭时的圆点、滑块手柄：要和灰色轨道拉开对比，深色主题用接近白的文字色。
fn knob_color(theme: &Theme) -> Color {
    let colors = ui_colors(theme);
    match colors.mode {
        AppearanceMode::Light => colors.surface_container_lowest,
        AppearanceMode::Dark => colors.on_surface,
    }
}

