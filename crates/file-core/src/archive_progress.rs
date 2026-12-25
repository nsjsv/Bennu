//! 压缩与解压共用的进度形状。

/// 7z 只报整体百分比，字节是按它换算的；tar 按已读的压缩包字节算，事先不一定知道条目总数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveProgress {
    pub completed_bytes: u64,
    pub total_bytes: u64,
    pub completed_entries: usize,
    pub total_entries: Option<usize>,
}
