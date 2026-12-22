//! 传输占位行的渲染层:占位不进入目录数据模型,只在视图把真实条目流
//! 与队列派生的占位合并时插入。所有行都是纯静态容器——不包 button/
//! mouse_area、不发 Message、不注册拖拽命中,因此天然不可选中、不可
//! 交互,键盘导航按路径匹配时自动跳过。

use std::path::Path;

use crate::app::panes::BrowserPaneView;
use crate::app::FileBrowser;
use crate::model::{DirectoryEntrySnapshot, DirectoryOrderPhase, ExpandedDirectory};
use crate::transfer_placeholders::{IncomingPlaceholders, TransferSortOptions};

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
pub(crate) fn transfer_sort_for_root(browser: &FileBrowser) -> TransferSortOptions {
    TransferSortOptions {
        field: browser.options.sort_field,
        direction: browser.options.sort_direction,
        directories_first: browser.options.directories_first,
    }
}

/// 展开目录的排序配置:条目顺序由各自 directory_order_phase 记录,
/// directories_first 沿用根目录的(全局扫描选项)。
pub(crate) fn transfer_sort_for_expanded(
    root: TransferSortOptions,
    expanded: &ExpandedDirectory,
) -> TransferSortOptions {
    let (field, direction) = match expanded.directory_order_phase {
        DirectoryOrderPhase::Ready { field, direction } => (field, direction),
        DirectoryOrderPhase::WaitingForMetadata {
            field, direction, ..
        } => (field, direction),
    };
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
    let root = transfer_sort_for_root(browser);
    pane.expanded_directories
        .get(directory)
        .filter(|_| pane.current_directory() != Some(directory))
        .map_or(root, |expanded| transfer_sort_for_expanded(root, expanded))
}

fn column_directory_entries<'a>(
    pane: BrowserPaneView<'a>,
    directory: &Path,
) -> Option<&'a DirectoryEntrySnapshot> {
    if pane.current_directory() == Some(directory) {
        Some(pane.entries)
    } else {
        pane.expanded_directories
            .get(directory)
            .map(|expanded| &expanded.entries)
    }
}

/// 多栏合并流的格子数:视口越界自愈的内容高口径,占位计入。
pub(crate) fn column_transfer_item_count(
    browser: &FileBrowser,
    pane: BrowserPaneView<'_>,
    directory: &Path,
) -> usize {
    let Some(entries) = column_directory_entries(pane, directory) else {
        return 0;
    };
    entries.len() + IncomingPlaceholders::of(&browser.operation_queue, directory).len()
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
