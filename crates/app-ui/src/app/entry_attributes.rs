//! 给显示出来的条目读扩展属性：标签（文件名旁的圆点、列表的标签列），文件夹再读样式（颜色、小图标、
//! 封面）。看得见哪些条目由缩略图调度那三处算（列表、图标、多栏，滚动、加载、展开、改窗口大小后都会
//! 重算），交到这里记下；update 出口一次发出读取。每屏几十个条目，文件一次 `getxattr`、文件夹两次。

use std::collections::HashMap;
use std::path::PathBuf;

use file_core::DirectoryEntry;
use iced::Task;

use super::FileBrowser;
use crate::model::Message;
use crate::thumbnail_cache::ThumbnailScope;

#[derive(Debug, Default)]
pub(crate) struct EntryAttributeReads {
    /// 每个显示位置现在这一屏还没读的条目。新的一屏替换旧的：滚动中一闪而过的行不读，
    /// 和缩略图一样停下来才读停住时看得见的。
    wanted: HashMap<ThumbnailScope, Vec<DirectoryEntry>>,
    /// 在读的条目。读完写进条目自己的格子，看格子就知道读完了，不用等消息回来。
    in_flight: HashMap<PathBuf, DirectoryEntry>,
}

impl EntryAttributeReads {
    /// 这个位置现在显示着这些条目。
    pub(crate) fn want<'a>(
        &mut self,
        scope: ThumbnailScope,
        entries: impl IntoIterator<Item = &'a DirectoryEntry>,
    ) {
        self.in_flight.retain(|_, entry| entry.tags().is_none());
        let unread = entries
            .into_iter()
            .filter(|entry| entry.tags().is_none() && !self.in_flight.contains_key(entry.path()))
            .cloned()
            .collect::<Vec<_>>();
        if unread.is_empty() {
            self.wanted.remove(&scope);
        } else {
            self.wanted.insert(scope, unread);
        }
    }

    /// 不在滚动的位置上记下的条目，交出去读。
    pub(super) fn take_resting(
        &mut self,
        moving: impl Fn(&ThumbnailScope) -> bool,
    ) -> Vec<DirectoryEntry> {
        let mut entries = Vec::new();
        self.wanted.retain(|scope, wanted| {
            if moving(scope) {
                return true;
            }
            for entry in wanted.drain(..) {
                if !self.in_flight.contains_key(entry.path()) {
                    self.in_flight
                        .insert(entry.path().to_path_buf(), entry.clone());
                    entries.push(entry);
                }
            }
            false
        });
        entries
    }
}

impl FileBrowser {
    /// `update` 出口：把不在滚动的位置上记下的条目一次读完。读到的写进条目自己的记录，指向它的
    /// 句柄都看得到。大多数条目什么都没有，读完界面上什么都不变：只有读到标签或文件夹样式时才发消息
    /// 让界面重画。
    pub(super) fn start_entry_attribute_reads(&mut self) -> Task<Message> {
        let thumbnails = &self.thumbnail_cache;
        let entries = self
            .entry_attribute_reads
            .take_resting(|scope| thumbnails.is_moving(scope));
        if entries.is_empty() {
            return Task::none();
        }
        Task::future(async move {
            tokio::task::spawn_blocking(move || {
                file_core::read_entry_attributes(&entries);
                entries.iter().any(|entry| {
                    entry.tags().is_some_and(|tags| !tags.is_empty())
                        || entry.folder_style().is_some_and(|style| !style.is_default())
                })
            })
            .await
            .unwrap_or(false)
        })
        .then(|found| {
            if found {
                Task::done(Message::EntryAttributesFound)
            } else {
                Task::none()
            }
        })
    }
}
