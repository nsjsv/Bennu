//! 文本预览上方的搜索条 / 跳行条里的字。

use bennu_localization::tr;

use crate::text_document::SearchSummary;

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
