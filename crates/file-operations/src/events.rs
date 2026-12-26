//! 执行器在运行中向界面汇报的事件。执行器不认识界面的消息类型:
//! 界面自己把事件映射成消息,终态由执行函数的返回值给出,不走这条通道。

use std::path::PathBuf;

use bennu_localization::format_file_size;
use file_core::SpaceShortage;

use crate::outcome::CompletedTransfer;
use crate::progress::{FileOperationProgressUpdate, TransferEntrySnapshot};

/// 通道满时发送方会等界面取走:列表增量、路径迁移和搜索刷新都靠这些事件,
/// 丢了就再也补不回来。
pub const FILE_OPERATION_EVENT_CAPACITY: usize = 32;

/// 一条事件最多带这么多项：界面一次收一条，几千项挤在一条里要占住它好几帧。
pub(crate) const ITEMS_PER_EVENT: usize = 500;

pub type FileOperationEventSender = tokio::sync::mpsc::Sender<FileOperationEvent>;

#[derive(Debug, Clone)]
pub enum FileOperationEvent {
    Progressed {
        task_id: u64,
        update: FileOperationProgressUpdate,
    },
    /// 复制、移动传入目标目录的条目（占位行）变了：只带变了的项。复制开头先报一遍全部（排队中）。
    IncomingChanged {
        task_id: u64,
        changes: Vec<TransferEntrySnapshot>,
    },
    /// 动手前数的时候已经数过多少项；任务仍算“准备中”。
    Scanned { task_id: u64, scanned_items: usize },
    /// 跨盘移动都拷完了：等目标盘真写到盘上，写完才删源。
    Flushing { task_id: u64 },
    /// 已经移到位的项（随进度一起成批发出）：界面立刻迁移路径、刷新列表，不等整个任务结束。
    MovesRenamed {
        task_id: u64,
        moves: Vec<CompletedTransfer>,
    },
    /// 目标盘放不下:任务还一个字节都没写,停着等用户——界面收到就把它暂停并问「重试/取消」,
    /// 恢复运行就重新算,取消就按取消收尾。
    SpaceShortage {
        task_id: u64,
        shortage: SpaceShortage,
    },
    /// 包内成员提取缺密码或密码错误:执行器按失败收尾,界面询问密码后让用户重新入队。
    ArchiveMemberPasswordRequested {
        sources: Vec<PathBuf>,
        destination: PathBuf,
        invalid_retry: bool,
    },
}

/// 往哪儿写、要多少、剩多少：问用户的框里和失败的原因里都是这一句。
pub fn space_shortage_reason(shortage: &SpaceShortage) -> String {
    tr!(
        "%1 needs %2, but only %3 is free there.",
        shortage.destination.to_string_lossy(),
        format_file_size(shortage.required_bytes),
        format_file_size(shortage.available_bytes)
    )
}
