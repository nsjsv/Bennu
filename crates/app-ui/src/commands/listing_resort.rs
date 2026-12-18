//! 列表整表重排在后台做：按文件信息（大小、时间）、按文件夹显示的大小重排，10 万项一次几十毫秒，
//! 界面线程上不能做。排好的快照连索引一起建好，另给出新位置对应的旧位置（选中按它平移）。

use crate::task::Task;
use file_core::sort_is_ready;

use crate::app::listing_order::ListingOrder;
use crate::model::{DirectoryEntrySnapshot, ListingResortRequest, Message, ResortReason};

/// 排好的列表：新快照，和新的第几位是旧的第几位。
#[derive(Debug, Clone)]
pub(crate) struct ResortedListing {
    pub(crate) entries: DirectoryEntrySnapshot,
    pub(crate) new_to_old: Vec<u32>,
}

pub(crate) fn resort_listing_command(
    request: ListingResortRequest,
    entries: DirectoryEntrySnapshot,
    order: ListingOrder,
) -> Task<Message> {
    let reason = request.reason;
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || resorted_listing(&entries, &order, reason))
                .await
                .ok()
                .flatten()
        },
        move |sorted| Message::ListingResorted(request, sorted),
    )
}

/// 按 `order` 排好的新快照（按路径找的索引也建好）。等文件信息才能排的，信息还没齐时没有。
pub(crate) fn resorted_listing(
    entries: &DirectoryEntrySnapshot,
    order: &ListingOrder,
    reason: ResortReason,
) -> Option<ResortedListing> {
    if matches!(reason, ResortReason::MetadataReady { .. })
        && !sort_is_ready(entries, order.options())
    {
        return None;
    }
    let new_to_old = order.sorted_indices(entries);
    let mut sorted = new_to_old
        .iter()
        .map(|index| entries[*index].clone())
        .collect::<DirectoryEntrySnapshot>();
    if let Some(directory) = entries.directory() {
        sorted = sorted.in_directory(directory);
    }
    sorted.build_path_index();
    Some(ResortedListing {
        entries: sorted,
        new_to_old: new_to_old.into_iter().map(|index| index as u32).collect(),
    })
}
