//! 右键菜单最上面那排横按钮：放哪几项、谁先谁后。和下面的行各管各的：行藏了按钮照样在。

use super::context_menu_items::FileAreaMenuItem;

/// 不重复；放几个随用户。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MenuButtons(Vec<FileAreaMenuItem>);

impl MenuButtons {
    /// 默认的都是四个，写着名字正好一行（2026-12-27 用户：「应该是顶部可以无限放。我们默认只放4个」）。
    pub(crate) fn for_entries() -> Self {
        Self(vec![
            FileAreaMenuItem::Move,
            FileAreaMenuItem::Copy,
            FileAreaMenuItem::Paste,
            FileAreaMenuItem::Rename,
        ])
    }

    pub(crate) fn for_blank_area() -> Self {
        Self(vec![
            FileAreaMenuItem::Paste,
            FileAreaMenuItem::NewFile,
            FileAreaMenuItem::NewFolder,
            FileAreaMenuItem::OpenTerminalHere,
        ])
    }

    /// 配置文件里写的：不认识的、放不上来的、重复的丢掉。
    pub(crate) fn from_config_values(stored: &[String]) -> Self {
        stored
            .iter()
            .filter_map(|id| FileAreaMenuItem::from_config_value(id))
            .filter(|item| item.can_be_a_button())
            .fold(Self(Vec::new()), |buttons, item| {
                match buttons.contains(item) {
                    true => buttons,
                    false => buttons.with(item, usize::MAX),
                }
            })
    }

    pub(crate) fn to_config_values(&self) -> Vec<String> {
        let ids = self.0.iter().map(|item| item.config_value().to_owned());
        ids.collect()
    }

    pub(crate) fn items(&self) -> &[FileAreaMenuItem] {
        &self.0
    }

    pub(crate) fn contains(&self, item: FileAreaMenuItem) -> bool {
        self.0.contains(&item)
    }

    /// 把 `item` 放到第 `slot` 格（超出去的放最后），后面的往后让；已经在上面的挪过去。
    pub(crate) fn with(&self, item: FileAreaMenuItem, slot: usize) -> Self {
        let mut buttons = self.without(item);
        buttons.0.insert(slot.min(buttons.0.len()), item);
        buttons
    }

    pub(crate) fn without(&self, item: FileAreaMenuItem) -> Self {
        let rest = self.0.iter().copied().filter(|each| *each != item);
        Self(rest.collect())
    }
}
