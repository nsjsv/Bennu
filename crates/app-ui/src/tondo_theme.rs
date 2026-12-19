//! Tondo 画的窗口跟着用户选的配色（怎么铺开见 `bennu_tondo::theme`）。

use crate::app::FileBrowser;

pub(crate) use bennu_tondo::theme::tag_dot;

/// 用户现在的配色、深浅。
pub(crate) fn of(browser: &FileBrowser) -> tondo_ui::Theme {
    let roles = bennu_theme::ui_colors(&browser.theme(browser.main_window_id()));
    bennu_tondo::theme::of(&roles, browser.user_config().color_scheme)
}
