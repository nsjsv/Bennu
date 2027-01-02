//! Tondo 画的窗口跟着用户选的配色（怎么铺开见 `bennu_tondo::theme`）。

use crate::app::FileBrowser;

use bennu_tondo::theme::clickable_pointer;
pub(crate) use bennu_tondo::theme::tag_dot;

/// 用户现在的配色、深浅。
pub(crate) fn of(browser: &FileBrowser) -> tondo_ui::Theme {
    let roles = browser.theme(browser.main_window_id());
    let config = browser.user_config();
    bennu_tondo::theme::of(
        &roles,
        config.color_scheme,
        config.accent_color,
        config.sidebar_style,
        config.window_transparency,
        config.corner_roundness,
        clickable_pointer(config.hand_pointer_on_controls),
    )
}
