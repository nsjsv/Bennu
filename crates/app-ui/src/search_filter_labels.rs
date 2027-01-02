//! 搜索筛选条上写的字：各个筛选按钮上的当前值、结果数、提示。

use file_search::{SearchMatchMode, SearchTextScope, TagFilter, TagFilters, TagJoin};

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

/// 「标签」按钮上、只按标签找的标题上：「工作 且 甲，不要 丙」。没按标签找时是 `None`。
pub(crate) fn tags_label(tags: &TagFilters) -> Option<String> {
    let joined = |tags: &[TagFilter], join: fn(String, &str) -> String| {
        let mut names = tags.iter().map(|tag| tag.name.as_str());
        let first = names.next()?.to_owned();
        Some(names.fold(first, join))
    };
    let any = |before, name: &str| tr!("%1 or %2", before, name);
    let wanted = match tags.join {
        TagJoin::All => joined(&tags.wanted, |before, name| tr!("%1 and %2", before, name)),
        TagJoin::Any => joined(&tags.wanted, any),
    };
    match (wanted, joined(&tags.unwanted, any)) {
        (Some(wanted), Some(unwanted)) => Some(tr!("%1, not %2", wanted, unwanted)),
        (None, Some(unwanted)) => Some(tr!("Without %1", unwanted)),
        (wanted, None) => wanted,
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
    let preset = filters.date_preset.label();
    if filters.date_preset == SearchDatePreset::Any {
        return preset;
    }
    match filters.date_field {
        // 多半就是它，按钮上不写：英文里写了，这一排放不下结果数，列表跟着往下跳一行。
        SearchDateField::Modified => preset,
        SearchDateField::Created => tr!("Created · %1", preset),
        SearchDateField::Accessed => tr!("Accessed · %1", preset),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tags_searched_for_read_as_a_sentence() {
        let label = |wanted: &[&str], join, unwanted: &[&str]| {
            let group = |names: &[&str]| {
                let named = |name: &&str| TagFilter {
                    name: (*name).to_owned(),
                    color: None,
                };
                names.iter().map(named).collect()
            };
            tags_label(&TagFilters {
                wanted: group(wanted),
                join,
                unwanted: group(unwanted),
            })
        };
        assert_eq!(label(&[], TagJoin::All, &[]), None);
        assert_eq!(label(&["a"], TagJoin::All, &[]).unwrap(), "a");
        assert_eq!(label(&["a", "b"], TagJoin::Any, &[]).unwrap(), "a or b");
        assert_eq!(
            label(&["a", "b"], TagJoin::All, &["c"]).unwrap(),
            "a and b, not c"
        );
        assert_eq!(
            label(&[], TagJoin::All, &["c", "d"]).unwrap(),
            "Without c or d"
        );
    }
}
