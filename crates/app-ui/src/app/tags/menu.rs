//! 右键菜单里那一排常用的标签：打开菜单时读选中的几样各有哪些，点一个就写，菜单不关，可以接着点。

use std::path::PathBuf;
use std::sync::Arc;

use file_core::Tag;

use super::selection::{EditedTags, SelectionTags, TargetTags};
use super::{FileBrowser, TagMessage};
use crate::model::Message;
use crate::task::Task;

/// 菜单对着的那一批，和菜单开着时点过的改动。
#[derive(Debug, Clone, Default)]
pub(crate) struct MenuTags {
    /// 第几次打开菜单：上一次的读完了不算这一次的。
    opening: u64,
    /// 和标签一起读到，读到前是空的。
    targets: Arc<[PathBuf]>,
    edited: EditedTags,
    /// 打开菜单那一刻的常用标签。
    favorites: Vec<Tag>,
}

impl MenuTags {
    /// 读到前是 None。
    pub(crate) fn shown(&self) -> Option<&SelectionTags> {
        self.edited.shown()
    }

    pub(crate) fn favorites(&self) -> &[Tag] {
        &self.favorites
    }
}

impl FileBrowser {
    /// 右键菜单打开时：起一次读（选中项各有哪些标签），读到了圆点里才有勾。
    pub(in crate::app) fn read_menu_tags(&mut self) -> Task<Message> {
        let chosen = self.operation_targets();
        let opening = self.menu_tags.opening + 1;
        self.menu_tags = MenuTags {
            opening,
            favorites: self.user_config.tag_list.favorites().to_vec(),
            ..MenuTags::default()
        };
        if chosen.is_empty() {
            return Task::none();
        }
        // 全选几万个时路径也在后台拿出来：在这里拿菜单要等它。
        let read = tokio::task::spawn_blocking(move || {
            let targets: Arc<[PathBuf]> = chosen.paths().into();
            let tags = TargetTags::read(&targets);
            (targets, tags)
        });
        Task::perform(read, move |read| {
            let (targets, tags) = read.expect("读标签的线程不会崩");
            Message::Tags(TagMessage::MenuTagsRead {
                opening,
                targets,
                tags,
            })
        })
    }

    pub(super) fn accept_menu_tags(
        &mut self,
        opening: u64,
        targets: Arc<[PathBuf]>,
        tags: TargetTags,
    ) -> Task<Message> {
        if self.menu_tags.opening != opening {
            return Task::none();
        }
        self.menu_tags.targets = targets;
        let edits = self.menu_tags.edited.accept_read(tags);
        self.edit_tags(self.menu_tags.targets.clone(), edits)
    }

    pub(super) fn toggle_menu_tag(&mut self, tag: Tag) -> Task<Message> {
        let edit = self.menu_tags.edited.toggle(tag);
        self.edit_tags(self.menu_tags.targets.clone(), edit.into_iter().collect())
    }
}
