//! 搜索筛选栏上的下拉里点一下就定下来的选项。

use file_search::SearchTextScope;

use super::{SearchDatePreset, SearchDirectoryScope, SearchSizePreset};

/// 类型（多选）和时间种类（选完还要挑范围）不在这里，点了下拉不关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchFilterPick {
    Scope(SearchDirectoryScope),
    TextScope(SearchTextScope),
    DatePreset(SearchDatePreset),
    Size(SearchSizePreset),
}
