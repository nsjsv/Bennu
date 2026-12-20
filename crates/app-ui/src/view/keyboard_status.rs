//! 底栏上的键盘状态：打字跳转正在打的字，vim 的 `/` 跳转、待定的第一个键、范围选择，
//! 以及按了不适用的动作快捷键时的说明。


use crate::app::FileBrowser;

/// 现在要说的键盘状态；没有要说的是 `None`。两个外壳的栏上写同一句。
pub(crate) fn keyboard_status(browser: &FileBrowser) -> Option<String> {
    let typed = browser.type_ahead.typed();
    let now = std::time::Instant::now();
    Some(if let Some(hint) = &browser.action_hint {
        hint.text.clone()
    } else if browser.vim.is_jumping(now) {
        format!("/{typed}")
    } else if let Some(first) = browser.vim.pending_key() {
        format!("{first}…")
    } else if !typed.is_empty() {
        tr!("Jump to: %1", typed)
    } else if browser.vim.is_visual() {
        tr!("-- Select --")
    } else {
        return None;
    })
}
