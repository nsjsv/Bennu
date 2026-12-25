//! 书架：从好几个文件夹里先放到一起、到了地方再一次拿走的文件。只记着它们在哪，放上来、拿下去都不动文件；关了程序就不
//! 记了。
//!
//! 书架上的在这里改了名、上级文件夹挪了，跟着走；它自己被挪到别处（从书架拿走的也是这样）、删掉了，就不在书架上了。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, DiscoveredDirectoryEntry};
use file_operations::{path_after_completed_migrations, CompletedPathMigrations};

use super::FileBrowser;
use crate::model::{Message, PendingOperation, TransferSources};
use crate::task::Task;

/// 收着时一摞最多露几张，展开时最多列几个：只给看得见的这些做缩略图。
const PILED: usize = 3;
const LISTED: usize = 100;

#[derive(Default)]
pub(crate) struct Shelf {
    /// 按放上来的先后，不重。
    items: Vec<DirectoryEntry>,
    is_open: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum ShelfMessage {
    /// 要放上来的在后台查过了：查得到的，和查不到的（名字、为什么）。
    Inspected {
        found: Vec<DirectoryEntry>,
        unreadable: Vec<(PathBuf, String)>,
    },
    Pressed,
    Dismissed,
    TakenOff(PathBuf),
    Cleared,
    CopyHerePressed,
    MoveHerePressed,
}

impl Shelf {
    pub(crate) fn items(&self) -> &[DirectoryEntry] {
        &self.items
    }

    /// 一摞里露着的几张，最上面的在最后。
    pub(crate) fn piled(&self) -> &[DirectoryEntry] {
        &self.items[self.items.len().saturating_sub(PILED)..]
    }

    /// 展开时列出来的那些，同样是最后放上来的。
    pub(crate) fn listed(&self) -> &[DirectoryEntry] {
        &self.items[self.items.len().saturating_sub(LISTED)..]
    }

    pub(super) fn shown(&self) -> &[DirectoryEntry] {
        match self.is_open {
            true => self.listed(),
            false => self.piled(),
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.is_open
    }

    pub(super) fn close(&mut self) {
        self.is_open = false;
    }

    fn put(&mut self, items: Vec<DirectoryEntry>) {
        let mut held: HashSet<PathBuf> = self.paths().collect();
        let new = items
            .into_iter()
            .filter(|item| held.insert(item.path().to_path_buf()));
        self.items.extend(new);
    }

    pub(super) fn paths(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.items.iter().map(|item| item.path().to_path_buf())
    }

    /// 留下 `kept` 说留的。最后一个也拿走了就收起来：剩一块空的没什么好看。
    fn keep(&mut self, kept: impl FnMut(&mut DirectoryEntry) -> bool) {
        if self.items.is_empty() {
            return;
        }
        self.items.retain_mut(kept);
        self.is_open &= !self.items.is_empty();
    }

    pub(super) fn follow(&mut self, migrations: &CompletedPathMigrations) {
        self.keep(|item| {
            let itself = migrations.migration_of(item.path());
            let taken_away = itself.is_some_and(|migration| !migration.renames_in_place());
            let moved_to = path_after_completed_migrations(item.path(), migrations);
            if moved_to != item.path() {
                item.relocate(moved_to);
            }
            !taken_away
        });
    }

    pub(super) fn forget_removed(&mut self, removed: &[PathBuf]) {
        let removed: HashSet<&Path> = removed.iter().map(PathBuf::as_path).collect();
        self.keep(|item| {
            let mut around = item.path().ancestors();
            !around.any(|ancestor| removed.contains(ancestor))
        });
    }
}

impl FileBrowser {
    pub(super) fn put_on_shelf(&mut self, paths: Vec<PathBuf>) -> Task<Message> {
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || inspect(paths))
                    .await
                    .expect("查文件的那一下不会崩")
            },
            Message::Shelf,
        )
    }

    pub(super) fn handle_shelf_message(&mut self, message: ShelfMessage) -> Task<Message> {
        match message {
            ShelfMessage::Inspected { found, unreadable } => {
                self.shelf.put(found);
                if let Some((path, reason)) = unreadable.first() {
                    let name = path.file_name().unwrap_or(path.as_os_str());
                    self.show_global_error(tr!(
                        "Couldn't put %1 of the files on the shelf. %2: %3",
                        unreadable.len(),
                        name.to_string_lossy(),
                        reason
                    ));
                }
            }
            ShelfMessage::Pressed => self.shelf.is_open = !self.shelf.is_open,
            ShelfMessage::Dismissed => self.shelf.close(),
            ShelfMessage::TakenOff(path) => self.shelf.keep(|item| item.path() != path),
            ShelfMessage::Cleared => self.shelf.keep(|_| false),
            ShelfMessage::CopyHerePressed => return self.bring_shelf_here(PendingOperation::Copy),
            ShelfMessage::MoveHerePressed => return self.bring_shelf_here(PendingOperation::Move),
        }
        self.schedule_shelf_thumbnails();
        self.pump_thumbnail_queue()
    }

    /// 书架上的全放进现在看着的文件夹，和粘贴落在同一个地方。复制的还留在书架上；移动的挪完一个少一个
    /// （[`Shelf::follow`]），撞名没挪、取消了的还在。
    fn bring_shelf_here(
        &mut self,
        operation: fn(TransferSources) -> PendingOperation,
    ) -> Task<Message> {
        let Some(here) = self.paste_target() else {
            return Task::none();
        };
        self.shelf.close();
        let sources = TransferSources {
            paths: self.shelf.paths().collect(),
            access: desktop_linux::FileAccess::Own,
        };
        self.land_operation_in(here, operation(sources))
            .unwrap_or_else(Task::none)
    }
}

fn inspect(paths: Vec<PathBuf>) -> ShelfMessage {
    let (mut found, mut unreadable) = (Vec::with_capacity(paths.len()), Vec::new());
    for path in paths {
        match DiscoveredDirectoryEntry::read(&path) {
            Ok(entry) => found.push(entry.display_entry()),
            Err(error) => unreadable.push((path, error.to_string())),
        }
    }
    ShelfMessage::Inspected { found, unreadable }
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
