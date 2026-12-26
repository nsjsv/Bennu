//! 搜索筛选条上写的字：各个筛选按钮上的当前值、结果数、提示。

use file_search::{SearchMatchMode, SearchTextScope, TagFilter};

use crate::model::search::SearchFilterPresetState;
use crate::model::{
    SearchDateField, SearchDatePreset, SearchEntryTypePreset, SearchResultCompletion,
    SearchWorkspaceState, SEARCH_RESULT_TOTAL_LIMIT,
};

/// 类型名在按钮上最多写两个，再多写数量。
const NAMED_TYPE_LIMIT: usize = 2;

pub(crate) fn text_scope_label(scope: SearchTextScope) -> String {
    match scope {
        SearchTextScope::NameAndContent => tr!("Name & content"),
        SearchTextScope::NameOnly => tr!("Name only"),
    }
}

/// 「标签」按钮上：没选写「标签」，选一个写它的名字，多了写数量。
pub(crate) fn tags_label(required: &[TagFilter]) -> String {
    match required {
        [] => tr!("Tags"),
        [only] => only.name.clone(),
        several => tr!("%1 tags", several.len()),
    }
}

/// 已加载的结果数，还有下一页时带「+」；只是名字差不多的写明白。没有结果时不显示，列表的空提示会说明原因。
pub(crate) fn result_count_label(
    search: &SearchWorkspaceState,
    loaded_results: usize,
) -> Option<String> {
    if loaded_results == 0 {
        return None;
    }
    use SearchResultCompletion::{Complete, LimitReached, MoreAvailable};
    let more = match search.window.completion {
        Some(MoreAvailable | LimitReached) => "+",
        Some(Complete) | None => "",
    };
    Some(match (search.shows_similar_names(), more, loaded_results) {
        (true, more, _) => tr!(
            "No exact match. Similar names: %1",
            format!("{loaded_results}{more}")
        ),
        (false, "", 1) => tr!("1 result"),
        (false, "", _) => tr!("%1 results", loaded_results),
        (false, _, _) => tr!("%1+ results", loaded_results),
    })
}

/// 结果之外要说的话：退化、正则限制、翻页失败、部分结果、截断。空结果的原因在列表里说。
pub(crate) fn search_notices(search: &SearchWorkspaceState, loaded_results: usize) -> Vec<String> {
    let mut notices = Vec::new();
    if search.content_search_is_degraded() {
        notices.push(tr!(
            "Content indexing is unavailable; matching file names only."
        ));
    }
    if search.filters.match_mode == SearchMatchMode::Regex {
        notices.push(tr!("Regex mode matches file names only."));
    }
    if loaded_results > 0 {
        if let Some(failure) = &search.window.failure {
            notices.push(failure.clone());
        }
    }
    if search.window.completion == Some(SearchResultCompletion::LimitReached) {
        notices.push(tr!(
            "Only the first %1 results are listed. Narrow the search to find the rest.",
            SEARCH_RESULT_TOTAL_LIMIT
        ));
    }
    notices
}

/// 没选写「所有类型」；选一两种写名字（自定义后缀算一种，写「自定义」）；更多写数量。
pub(crate) fn types_label(
    filters: &SearchFilterPresetState,
    type_order: &[SearchEntryTypePreset],
) -> String {
    let mut names = type_order
        .iter()
        .filter(|entry_type| filters.entry_type_is_selected(**entry_type))
        .map(|entry_type| entry_type.label())
        .collect::<Vec<_>>();
    // 在设置里藏起来的类型仍可能选着（藏之前选的），也要算上。
    names.extend(
        filters
            .selected_entry_types
            .iter()
            .filter(|entry_type| !type_order.contains(entry_type))
            .map(|entry_type| entry_type.label()),
    );
    if filters.custom_extensions_are_active() {
        names.push(tr!("Custom"));
    }
    match names.len() {
        0 => tr!("All types"),
        1 => names.remove(0),
        count if count <= NAMED_TYPE_LIMIT => tr!("%1, %2", names[0].clone(), names[1].clone()),
        count => tr!("%1 types", count),
    }
}

/// 「任意时间」或「修改于近 7 天」。
pub(crate) fn time_label(filters: &SearchFilterPresetState) -> String {
    if filters.date_preset == SearchDatePreset::Any {
        return filters.date_preset.label();
    }
    let preset = filters.date_preset.label();
    match filters.date_field {
        SearchDateField::Modified => tr!("Modified · %1", preset),
        SearchDateField::Created => tr!("Created · %1", preset),
        SearchDateField::Accessed => tr!("Accessed · %1", preset),
    }
}
