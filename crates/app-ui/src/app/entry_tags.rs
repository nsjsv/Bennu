//! 给显示出来的条目读标签（文件名旁的圆点、列表的标签列）。看得见哪些条目由缩略图调度
//! 那三处算（列表、图标、多栏，滚动、加载、展开、改窗口大小后都会重算），交到这里记下；
//! update 出口一次发出读取。每屏几十个条目，各一次 `getxattr`。

use std::collections::HashSet;
use std::path::PathBuf;

use file_core::DirectoryEntry;
use iced::Task;

use super::FileBrowser;
use crate::model::Message;

#[derive(Debug, Default)]
pub(crate) struct EntryTagReads {
    wanted: Vec<DirectoryEntry>,
    in_flight: HashSet<PathBuf>,
}

impl EntryTagReads {
    /// 这些条目正显示着：还没读过、也没在读的记下来。
    pub(crate) fn want<'a>(&mut self, entries: impl IntoIterator<Item = &'a DirectoryEntry>) {
        for entry in entries {
            if entry.tags().is_none() && self.in_flight.insert(entry.path().to_path_buf()) {
                self.wanted.push(entry.clone());
            }
        }
    }

    fn take(&mut self) -> Vec<DirectoryEntry> {
        std::mem::take(&mut self.wanted)
    }

    fn finish(&mut self, paths: &[PathBuf]) {
        for path in paths {
            self.in_flight.remove(path);
        }
    }
}

impl FileBrowser {
    /// `update` 出口：把记下的条目一次读完。读到的写进条目自己的记录，指向它的句柄都看得到，
    /// 回来的消息只用来清在途、让界面重画。
    pub(super) fn start_entry_tag_reads(&mut self) -> Task<Message> {
        let entries = self.entry_tag_reads.take();
        if entries.is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    file_core::read_entry_tags(&entries);
                    entries
                        .into_iter()
                        .map(|entry| entry.path().to_path_buf())
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default()
            },
            Message::EntryTagsRead,
        )
    }

    pub(super) fn accept_entry_tags_read(&mut self, paths: Vec<PathBuf>) -> Task<Message> {
        self.entry_tag_reads.finish(&paths);
        Task::none()
    }
}
