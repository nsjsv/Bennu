//! 动作、收藏设备按钮换图标：按钮上画什么，编辑时的更改图标页。

use bennu_theme::icons::IconSymbol;
use file_core::ChosenIcon;

use super::icon_picker::IconPicker;
use super::FileBrowser;
use crate::model::Message;
use crate::task::Task;
use crate::toolbar::{ToolbarBar, ToolbarIcon, ToolbarItem};

/// 按钮上画什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolbarGlyph {
    /// 从「选择图标」里选的，盖住下面那个；画不出来就露出来。
    pub(crate) chosen: Option<ChosenIcon>,
    pub(crate) symbol: IconSymbol,
}

impl From<IconSymbol> for ToolbarGlyph {
    fn from(symbol: IconSymbol) -> Self {
        Self {
            chosen: None,
            symbol,
        }
    }
}

/// 更改图标页。
#[derive(Debug, Clone)]
pub(crate) struct ToolbarIconChoice {
    /// 在给哪一项换。
    pub(crate) item: ToolbarItem,
    /// 从这一页打开的「选择图标」。
    pub(crate) icon_picker: Option<IconPicker>,
}

impl FileBrowser {
    /// 换过图标的画换上的，没换过的画 `default`。
    pub(crate) fn toolbar_glyph(&self, item: &ToolbarItem, default: IconSymbol) -> ToolbarGlyph {
        match self.user_config.toolbar_icons.get(item) {
            Some(ToolbarIcon::Symbol(symbol)) => (*symbol).into(),
            Some(ToolbarIcon::Chosen(chosen)) => ToolbarGlyph {
                chosen: Some(chosen.clone()),
                symbol: default,
            },
            None => default.into(),
        }
    }

    /// 能换图标的项原来的图标：设备按它的类型，动作都一样。
    pub(crate) fn custom_icon_default(&self, item: &ToolbarItem) -> IconSymbol {
        match item {
            ToolbarItem::LocalSendDevice(fingerprint) => self.local_send_device_look(fingerprint).0,
            _ => super::toolbar::ACTION_ICON,
        }
    }

    /// 编辑时右键栏上的项：能换图标的（动作、收藏设备）把面板换成更改图标页。
    pub(super) fn open_toolbar_icon_choice(&mut self, bar: ToolbarBar, index: usize) {
        let item = self.user_config.toolbars.items(bar).get(index).cloned();
        if let (Some(editing), Some(item)) = (
            self.toolbar_editing.as_mut(),
            item.filter(ToolbarItem::takes_custom_icon),
        ) {
            editing.icon_choice = Some(ToolbarIconChoice {
                item,
                icon_picker: None,
            });
            editing.reset_confirmation = false;
        }
    }

    fn toolbar_icon_choice(&self) -> Option<&ToolbarIconChoice> {
        self.toolbar_editing.as_ref()?.icon_choice.as_ref()
    }

    /// 更改图标页里的那一项从「选择图标」里选过的。
    pub(super) fn toolbar_chosen_icon(&self) -> Option<&ChosenIcon> {
        let item = &self.toolbar_icon_choice()?.item;
        match self.user_config.toolbar_icons.get(item)? {
            ToolbarIcon::Chosen(chosen) => Some(chosen),
            ToolbarIcon::Symbol(_) => None,
        }
    }

    /// 「选择图标」里挑了这个。
    pub(super) fn use_toolbar_icon(&mut self, icon: ChosenIcon) -> Task<Message> {
        let Some(choice) = self.toolbar_icon_choice() else {
            return Task::none();
        };
        self.change_toolbar_icon(choice.item.clone(), Some(ToolbarIcon::Chosen(icon)))
    }

    /// 挑了图标、恢复默认：换上、存，回到项目列表。
    pub(super) fn change_toolbar_icon(
        &mut self,
        item: ToolbarItem,
        icon: Option<ToolbarIcon>,
    ) -> Task<Message> {
        match icon {
            Some(icon) => {
                self.user_config.toolbar_icons.set(item, icon);
            }
            None => self.user_config.toolbar_icons.reset(&item),
        }
        if let Some(editing) = self.toolbar_editing.as_mut() {
            editing.icon_choice = None;
        }
        self.persist_user_preferences_command()
    }
}

#[cfg(test)]
#[path = "toolbar_icons_tests.rs"]
mod tests;
