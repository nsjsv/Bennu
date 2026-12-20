//! 文本预览上方的搜索条 / 跳行条。
//!
//! 条里的输入框聚焦时，Esc、Enter、Shift+Enter、F3、Ctrl+F、Ctrl+G 由外面一层先接住：
//! 输入框自己只认 Enter（不分 Shift），Esc 会被它吃掉只失焦。焦点在不在条里，由这一层
//! 对自己的子树跑一次焦点操作得出，不另记状态。

use crate::task::Task;
use bennu_localization::tr;

use crate::text_document::SearchSummary;

/// 打开条后键盘给输入框，已有的文字全选（直接打字就替换）。
pub(crate) fn focus_find_input<T: Send + 'static>() -> Task<T> {
    Task::request(crate::task::PreviewRequest::FocusFindInput)
}

/// 条里的输入框没有焦点时才发 `message`。宿主处理「被捕获的 Space 关预览」前用它确认
/// 这一下不是在输入框里打字：问宿主（[`crate::task::PreviewRequest::ReadFindInputFocus`]）。宿主答不上来
/// （丢了回话）时不发：宁可这一下不关，也不在打字时把预览关掉。
pub fn unless_find_input_focused<T>(message: T) -> Task<T>
where
    T: Clone + Send + 'static,
{
    let (reply, answer) = futures::channel::oneshot::channel();
    Task::request(crate::task::PreviewRequest::ReadFindInputFocus(reply))
        .chain(Task::future(async move {
            match answer.await {
                Ok(false) => Some(message),
                // 在输入框里打字，或者宿主答不上来：不发。
                Ok(true) | Err(_) => None,
            }
        }))
        .and_then(Task::done)
}

/// 「3/17」；还没搜完加「+」；当前匹配的序号还没数到是「–」。
pub(crate) fn summary_label(summary: Option<SearchSummary>) -> String {
    let Some(summary) = summary else {
        return String::new();
    };
    if summary.finished && summary.total == 0 {
        return tr!("No results");
    }
    if !summary.finished && summary.total == 0 && summary.ordinal.is_none() {
        return tr!("Searching…");
    }
    let ordinal = summary
        .ordinal
        .map_or_else(|| "–".to_owned(), |ordinal| ordinal.to_string());
    let more = if summary.finished { "" } else { "+" };
    format!("{ordinal}/{}{more}", summary.total)
}

#[cfg(test)]
#[path = "text_find_bar_tests.rs"]
mod tests;
