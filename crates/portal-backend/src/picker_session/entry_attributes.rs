//! 给看得见的条目读扩展属性：标签（名字后的圆点），文件夹再读样式（颜色、小图标、封面）。与主程序同：
//! 只读显示出来的，滚动停下才读；读到的写进条目自己的格子，指向它的句柄都看得到。

use std::collections::HashSet;
use std::path::PathBuf;

use file_core::DirectoryEntry;

#[derive(Debug, Default)]
pub(crate) struct EntryAttributeReads {
    /// 眼前这一屏还没读的；新的一屏替换旧的。
    wanted: Vec<DirectoryEntry>,
    /// 在读的。读完看条目的格子就知道（`tags()` 不再是 `None`），不用等回信。
    in_flight: HashSet<PathBuf>,
}

impl EntryAttributeReads {
    /// 现在看得见这些条目。
    pub(super) fn want(&mut self, visible: Vec<DirectoryEntry>) {
        self.wanted = visible
            .into_iter()
            .filter(|entry| entry.tags().is_none() && !self.in_flight.contains(entry.path()))
            .collect();
    }

    /// 交出去读；读完了的从在读里去掉。
    pub(super) fn take(&mut self) -> Vec<DirectoryEntry> {
        let entries = std::mem::take(&mut self.wanted);
        self.in_flight
            .extend(entries.iter().map(|entry| entry.path().to_path_buf()));
        entries
    }

    /// 读完了（回信）：可以再要。
    pub(super) fn finished(&mut self, paths: &[PathBuf]) {
        for path in paths {
            self.in_flight.remove(path);
        }
    }
}

/// 阻塞：文件一次 `getxattr`、文件夹两次。读到标签或文件夹样式才值得重画。
pub(crate) fn read_attributes(entries: &[DirectoryEntry]) -> bool {
    file_core::read_entry_attributes(entries);
    entries.iter().any(|entry| {
        entry.tags().is_some_and(|tags| !tags.is_empty())
            || entry
                .folder_style()
                .is_some_and(|style| !style.is_default())
    })
}
