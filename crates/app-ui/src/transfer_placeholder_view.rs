//! 传输占位行:占位不进入目录数据模型,只在排行时插进真实条目流里。占位不可选中、不可交互,键盘导航自动跳过。

use std::path::Path;

use crate::app::panes::BrowserPaneView;
use crate::app::FileBrowser;
use crate::model::{BrowserLocation, ExpandedDirectory, ListSortPreference};
use crate::transfer_placeholders::TransferSortOptions;

/// 根目录分组划分:目录置顶 + 文件段按组分段,列表/大图的当前目录
/// 共用(网格侧经 icon_grid_layout 的分组入参消费)。
#[path = "transfer_placeholder_view/root_grouping.rs"]
pub(crate) mod root_grouping;

#[path = "transfer_placeholder_view/list_row_layout.rs"]
mod list_row_layout;
pub(crate) use list_row_layout::ListRowLayout;
pub(crate) use list_row_layout::ListTransferRow;
pub(crate) use list_row_layout::{ItemKey, ItemKeys};
#[path = "transfer_placeholder_view/list_rows.rs"]
mod list_rows;
pub(crate) use list_rows::{list_row_layout, ListRowCache};

/// 根目录(当前视图目录)的排序配置:与扫描侧使用的选项同源。
pub(crate) fn transfer_sort_for_root(
    browser: &FileBrowser,
    location: &BrowserLocation,
) -> TransferSortOptions {
    let ListSortPreference { field, direction } = browser.root_sort(location);
    TransferSortOptions {
        field,
        direction,
        directories_first: browser.options.directories_first,
    }
}

/// 展开目录的排序配置:条目顺序由各自 directory_order_phase 记录,
/// directories_first 沿用根目录的(全局扫描选项)。
pub(crate) fn transfer_sort_for_expanded(
    root: TransferSortOptions,
    expanded: &ExpandedDirectory,
) -> TransferSortOptions {
    let ListSortPreference { field, direction } = expanded.directory_order_phase.sort();
    TransferSortOptions {
        field,
        direction,
        directories_first: root.directories_first,
    }
}

/// 窗格里 `directory` 这个文件夹的排序：正看着的按扫描选项，展开的、分栏里打开的按它自己的。
pub(crate) fn transfer_sort_in(
    browser: &FileBrowser,
    pane: BrowserPaneView<'_>,
    directory: &Path,
) -> TransferSortOptions {
    let root = transfer_sort_for_root(browser, pane.location);
    pane.expanded_directories
        .get(directory)
        .filter(|_| pane.current_directory() != Some(directory))
        .map_or(root, |expanded| transfer_sort_for_expanded(root, expanded))
}

#[cfg(test)]
#[path = "transfer_placeholder_view/root_grouping_tests.rs"]
mod root_grouping_tests;

#[cfg(test)]
#[path = "transfer_placeholder_view/stripe_index_tests.rs"]
mod stripe_index_tests;

#[cfg(test)]
#[path = "transfer_placeholder_view/row_stream_tests.rs"]
mod tests;
