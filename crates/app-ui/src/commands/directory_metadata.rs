use crate::task::Task;
use file_core::{
    resolve_directory_metadata, DirectoryEntry, DirectoryMetadataRequest, DirectoryMetadataResolver,
};
use file_operations::file_error_text;
use tokio_util::sync::CancellationToken;

use crate::model::{
    DirectoryEntrySnapshot, DirectoryMetadataLoadFailure, DirectoryMetadataLoadRequest, Message,
};

/// 要补哪些条目：点名的几个，或一份列表里的一大批（还缺哪些在后台挑，界面线程不逐个复制、不逐个看）。
pub(crate) enum MetadataTargets {
    Entries(Vec<DirectoryEntry>),
    WholeListing {
        entries: DirectoryEntrySnapshot,
        scope: ListingScope,
    },
    /// 列表里选中的这些下标（全选、Shift 范围、框选的一大段）。
    Chosen {
        entries: DirectoryEntrySnapshot,
        indices: Vec<u32>,
    },
}

/// 整份列表要哪些条目：同一份列表、同一类信息、同一种要法同时只有一个在补。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ListingScope {
    /// 只要文件（状态栏合计不算文件夹）。
    Files,
    /// 文件夹也要（按大小、时间排序要全部条目）。
    Everything,
}

impl ListingScope {
    fn wants(self, entry: &DirectoryEntry) -> bool {
        match self {
            Self::Files => entry.kind() != file_core::FileKind::Directory,
            Self::Everything => true,
        }
    }
}

pub(crate) fn load_directory_metadata_command(
    request: DirectoryMetadataLoadRequest,
    targets: MetadataTargets,
    resolver: DirectoryMetadataResolver,
    cancellation: CancellationToken,
) -> Task<Message> {
    let requirement = request.requirement;
    let request_generation = request.request_generation;
    Task::perform(
        async move {
            let targets = match targets {
                MetadataTargets::Entries(targets) => targets,
                MetadataTargets::WholeListing { entries, scope } => entries
                    .iter()
                    .filter(|entry| scope.wants(entry) && entry.awaits_metadata(requirement))
                    .cloned()
                    .collect(),
                MetadataTargets::Chosen { entries, indices } => indices
                    .iter()
                    .filter_map(|index| entries.get(*index as usize))
                    .filter(|entry| entry.awaits_metadata(requirement))
                    .cloned()
                    .collect(),
            };
            let core_request = DirectoryMetadataRequest {
                request_generation,
                requirement,
                targets,
            };
            match resolve_directory_metadata(resolver, core_request, cancellation).await {
                Ok(resolution) => Ok(resolution),
                Err(file_core::FileError::Cancelled) => {
                    Err(DirectoryMetadataLoadFailure::Cancelled)
                }
                Err(error) => Err(DirectoryMetadataLoadFailure::ReadFailed(file_error_text(
                    &error,
                ))),
            }
        },
        move |outcome| Message::DirectoryMetadataResolved(request, outcome),
    )
}
