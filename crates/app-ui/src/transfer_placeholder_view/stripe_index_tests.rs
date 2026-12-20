// 条纹相位不变量的单元测试:与实现分文件以守住单文件 800 行约束。
// 覆盖:组头不消耗序号、占位/状态行各占一个序号、展开子目录与根目录
// 共用一个计数器、组间不重置、None 模式下序号 == 原条目序(回归锚点)、
// 占位插入前后同一行条纹不变(修复传输期条纹跳变的老缺陷)。
// 占位直接交给行流构建器的根目录,与渲染走同一条合并路径,
// 不需要为测试拼装真实操作队列任务。
use std::path::PathBuf;

use file_core::{DirectoryEntry, EntryMetadata, FileKind, SortDirection, SortField};

use super::*;
use crate::config;
use crate::model::BrowserLocation;
use crate::model::{ExpandedDirectory, ExpandedDirectoryStatus, FileGroupingMode};
use crate::transfer_placeholders::TransferPlaceholder;

pub(super) fn file_entry(path: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )
}

pub(super) fn directory_entry(path: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::Directory,
        EntryMetadata::default(),
        false,
    )
}

pub(super) fn file_placeholder(name: &str) -> TransferPlaceholder {
    TransferPlaceholder {
        name: name.to_owned(),
        target: std::path::Path::new("/workspace").join(name),
        is_directory: false,
        progress: None,
        total_bytes: None,
        enqueued_at: std::time::SystemTime::UNIX_EPOCH,
    }
}

pub(super) fn browser_with_entries(
    entries: Vec<DirectoryEntry>,
    grouping: FileGroupingMode,
) -> crate::app::FileBrowser {
    let mut user_config = config::default_user_config();
    user_config.file_grouping = grouping;
    let (mut browser, _) = FileBrowser::new(user_config);
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser
        .tab_mut()
        .choose_view_mode(crate::model::BrowserViewMode::List);
    browser.tab_mut().entries = entries.into();
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    // 分组键平时在后台算（读目录时、update 出口），这里当场算好。
    browser.compute_root_groups_now();
    browser
}

pub(super) fn expanded(
    entries: Vec<DirectoryEntry>,
    status: ExpandedDirectoryStatus,
) -> ExpandedDirectory {
    ExpandedDirectory {
        entries: entries.into(),
        listing_source: None,
        status,
        is_expanded: true,
        is_collapsing: false,
        animation_progress: 1.0,
        load_generation: 0,
        load_context: None,
        load_cancel: None,
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: SortField::Name,
            direction: SortDirection::Ascending,
        },
    }
}

