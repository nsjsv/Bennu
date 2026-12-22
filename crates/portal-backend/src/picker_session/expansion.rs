//! 目录原地展开：展开后摊平的行，和每个展开着的目录读到的内容。

use file_core::entry::DirectoryEntry;

use super::DirectoryListing;

/// 摊平后的可见行：根条目与展开着的子级按深度排列。
pub(crate) struct PickerRow {
    pub(crate) entry: DirectoryEntry,
    pub(crate) depth: usize,
    /// 这个目录展开着（内容可能还在读）。
    pub(crate) is_open: bool,
}

/// 一个展开着的目录的内容；收起就拿掉。
pub(crate) struct ExpansionState {
    pub(crate) listing: DirectoryListing,
}
