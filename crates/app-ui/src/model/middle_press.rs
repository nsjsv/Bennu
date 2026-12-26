//! 中键按在一个条目上做什么。

use file_core::{DirectoryEntry, FileKind};

use super::{BrowserPaneId, Message};

/// 条目中键按压的消息路由契约：真实目录、指向目录的链接沿用「开新标签/分屏」；其余
/// 条目（入口 gate 已保证是受支持压缩包）改为直接智能解压。按 kind
/// 而非扩展名判定——.zip 后缀的真实目录必须继续按目录处理，目录语义
/// 优先于压缩包扩展名。
pub(crate) fn entry_middle_press_message(
    pane_id: BrowserPaneId,
    entry: &DirectoryEntry,
) -> Message {
    if entry.followed_kind() == FileKind::Directory {
        Message::OpenDirectoryFromMiddleClick(pane_id, entry.path().to_path_buf())
    } else {
        Message::ArchiveMiddlePressed(pane_id, entry.path().to_path_buf())
    }
}

#[cfg(test)]
#[path = "middle_press_routing_tests.rs"]
mod tests;
