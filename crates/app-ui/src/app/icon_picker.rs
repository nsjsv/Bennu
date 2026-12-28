//! 「选择图标」窗口：给文件夹、启动器、工具栏按钮挑图标都是它。状态放在给谁挑、就放在谁的状态里：属性窗口换了目标、
//! 编辑的框关了，它跟着没有，不会写到别的东西上。

use std::path::PathBuf;
use std::sync::Arc;

use desktop_linux::{IconTheme, LauncherText};
use file_core::{ChosenIcon, FolderStyleEdit};

use super::launcher_editing::{written_icon, LauncherField};
use super::FileBrowser;
use crate::icon_catalog::{IconCatalog, IconCategory, ShownIcons};
use crate::model::Message;
use crate::task::Task;
use crate::tondo_windows::SideWindow;

/// 给什么挑。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IconUse {
    /// 属性窗口里的文件夹。
    Folder,
    /// 正在编辑的启动器。
    Launcher,
    /// 它的一项快捷操作，按标识认。
    LauncherShortcut(String),
    /// 工具栏「更改图标」页里的那一项。
    ToolbarItem,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IconPicker {
    /// 第几次开的：选图片的对话框还开着时又给别的挑了，挑来的图片不能落到后来的上面。
    pub(crate) opening: u64,
    pub(super) used_for: IconUse,
    pub(crate) icons: PickableIcons,
    pub(crate) query: String,
    /// 没有是全部。
    pub(crate) category: Option<IconCategory>,
    pub(crate) selected: Option<ChosenIcon>,
    pub(crate) shown: Arc<ShownIcons>,
    /// 选中的在 `shown` 里排第几；筛掉了的没有。
    pub(crate) selected_at: Option<usize>,
    /// 选图片的对话框没开成、选的图片读不了的原因。
    pub(crate) failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PickableIcons {
    /// 在等系统的图标主题，或者在列。
    Listing,
    Listed(Arc<IconCatalog>),
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) enum IconPickerMessage {
    /// 照这个主题列好了。
    Listed(Arc<IconTheme>, Result<Arc<IconCatalog>, String>),
    QueryChanged(String),
    CategoryChosen(Option<IconCategory>),
    Selected(Option<ChosenIcon>),
    /// 就用它，窗口关掉。
    Chosen(ChosenIcon),
    PictureRequested,
    /// 第几次开的窗口问的。
    PictureAnswered(u64, Result<Option<PathBuf>, String>),
}

impl IconPicker {
    fn new(opening: u64, used_for: IconUse, selected: Option<ChosenIcon>) -> Self {
        Self {
            opening,
            used_for,
            icons: PickableIcons::Listing,
            query: String::new(),
            category: None,
            selected,
            shown: Arc::default(),
            selected_at: None,
            failure: None,
        }
    }

    /// 清单、搜索的字、类别变了：重新筛。
    fn filter(&mut self) {
        let PickableIcons::Listed(catalog) = &self.icons else {
            return;
        };
        self.category = self
            .category
            .filter(|category| catalog.categories.contains(category));
        self.shown = Arc::new(catalog.matching(&self.query, self.category));
        self.find_selected();
    }

    fn find_selected(&mut self) {
        let PickableIcons::Listed(catalog) = &self.icons else {
            return;
        };
        self.selected_at = self.selected.as_ref().and_then(|selected| {
            let mut shown = self.shown.order.iter();
            shown.position(|at| catalog.icons[*at as usize].icon == *selected)
        });
    }
}

impl FileBrowser {
    /// 「选择图标」开着时在挑什么。
    pub(crate) fn icon_picker(&self) -> Option<&IconPicker> {
        let folder = self.properties.as_ref();
        let launcher = self.launcher_editing.as_ref();
        let toolbar = self.toolbar_editing.as_ref();
        let toolbar = toolbar.and_then(|editing| editing.icon_choice.as_ref());
        folder
            .and_then(|properties| properties.icon_picker.as_ref())
            .or_else(|| launcher.and_then(|editing| editing.icon_picker.as_ref()))
            .or_else(|| toolbar.and_then(|choice| choice.icon_picker.as_ref()))
    }

    /// 放得下它的几个地方。窗口只有一个：同时最多一处有（[`Self::open_icon_picker`]）。
    fn icon_picker_slots(&mut self) -> impl Iterator<Item = &mut Option<IconPicker>> {
        let folder = self.properties.as_mut();
        let launcher = self.launcher_editing.as_mut();
        let toolbar = self.toolbar_editing.as_mut();
        let toolbar = toolbar.and_then(|editing| editing.icon_choice.as_mut());
        [
            folder.map(|properties| &mut properties.icon_picker),
            launcher.map(|editing| &mut editing.icon_picker),
            toolbar.map(|choice| &mut choice.icon_picker),
        ]
        .into_iter()
        .flatten()
    }

    pub(super) fn close_icon_picker(&mut self) {
        self.icon_picker_slots().for_each(|slot| *slot = None);
    }

    pub(super) fn handle_icon_picker_message(
        &mut self,
        message: IconPickerMessage,
    ) -> Task<Message> {
        let theme = self.system_icon_theme.clone();
        // 窗口已经关了，迟来的不管。
        let Some(picker) = self.icon_picker_slots().find_map(Option::as_mut) else {
            return Task::none();
        };
        match message {
            IconPickerMessage::Listed(listed, icons) => {
                // 列的时候系统又换了主题：等新的那一份。
                if theme.as_ref() == Some(&listed) {
                    picker.icons = match icons {
                        Ok(catalog) => PickableIcons::Listed(catalog),
                        Err(reason) => PickableIcons::Failed(reason),
                    };
                    picker.filter();
                }
            }
            IconPickerMessage::QueryChanged(query) => {
                picker.query = query;
                picker.filter();
            }
            IconPickerMessage::CategoryChosen(category) => {
                picker.category = category;
                picker.filter();
            }
            IconPickerMessage::Selected(icon) => {
                picker.selected = icon;
                picker.find_selected();
            }
            IconPickerMessage::Chosen(icon) => {
                let used_for = picker.used_for.clone();
                self.close_icon_picker();
                return self.use_icon(used_for, icon);
            }
            IconPickerMessage::PictureRequested => {
                picker.failure = None;
                let opening = picker.opening;
                return Task::perform(crate::commands::choose_icon_picture(), move |answer| {
                    send(IconPickerMessage::PictureAnswered(opening, answer))
                });
            }
            IconPickerMessage::PictureAnswered(opening, answer) if opening == picker.opening => {
                match answer {
                    Ok(Some(picture)) => {
                        let chosen = IconPickerMessage::Chosen(ChosenIcon::Picture(picture));
                        return Task::done(send(chosen));
                    }
                    Ok(None) => {}
                    Err(reason) => picker.failure = Some(reason),
                }
            }
            IconPickerMessage::PictureAnswered(..) => {}
        }
        Task::none()
    }

    /// 已经在给它挑：窗口提到前面。在给别的挑：换成给它。
    pub(super) fn open_icon_picker(&mut self, used_for: IconUse) -> Task<Message> {
        self.raise_tondo_window(SideWindow::IconPicker);
        if self
            .icon_picker()
            .is_some_and(|open| open.used_for == used_for)
        {
            return Task::none();
        }
        self.close_icon_picker();
        self.icon_pickers_opened += 1;
        let current = self.icon_used_for(&used_for);
        let picker = IconPicker::new(self.icon_pickers_opened, used_for, current);
        let slot = match &picker.used_for {
            IconUse::Folder => {
                let properties = self.properties.as_mut();
                properties.map(|properties| &mut properties.icon_picker)
            }
            IconUse::Launcher | IconUse::LauncherShortcut(_) => {
                let editing = self.launcher_editing.as_mut();
                editing.map(|editing| &mut editing.icon_picker)
            }
            IconUse::ToolbarItem => {
                let editing = self.toolbar_editing.as_mut();
                let choice = editing.and_then(|editing| editing.icon_choice.as_mut());
                choice.map(|choice| &mut choice.icon_picker)
            }
        };
        // 按钮按下以后那个框刚好关了。
        let Some(slot) = slot else {
            return Task::none();
        };
        *slot = Some(picker);
        self.icon_theme_wanted = true;
        self.list_pickable_icons()
    }

    fn icon_used_for(&self, used_for: &IconUse) -> Option<ChosenIcon> {
        match used_for {
            IconUse::Folder => {
                let single = self.properties.as_ref()?.single_snapshot()?;
                single.folder_style.as_ref().ok()?.icon.clone()
            }
            IconUse::Launcher => {
                written_icon(&self.launcher_editing.as_ref()?.launcher[LauncherText::Icon])
            }
            IconUse::LauncherShortcut(id) => {
                let mut shortcuts = self.launcher_editing.as_ref()?.launcher.shortcuts.iter();
                written_icon(&shortcuts.find(|shortcut| shortcut.id() == id)?.icon)
            }
            IconUse::ToolbarItem => self.toolbar_chosen_icon().cloned(),
        }
    }

    fn use_icon(&mut self, used_for: IconUse, icon: ChosenIcon) -> Task<Message> {
        match used_for {
            IconUse::Folder => self.edit_properties_folder_style(FolderStyleEdit::Icon(Some(icon))),
            IconUse::Launcher => {
                self.write_launcher_icon(LauncherField::Text(LauncherText::Icon), icon);
                Task::none()
            }
            IconUse::LauncherShortcut(id) => {
                self.write_launcher_icon(LauncherField::ShortcutIcon(id), icon);
                Task::none()
            }
            IconUse::ToolbarItem => self.use_toolbar_icon(icon),
        }
    }

    /// 照系统现在的图标主题列。还没读到的，读到时（[`Message::SystemIconThemeChanged`]）再来。
    pub(super) fn list_pickable_icons(&self) -> Task<Message> {
        let picking = self.icon_picker().is_some();
        let Some(theme) = self.system_icon_theme.clone().filter(|_| picking) else {
            return Task::none();
        };
        Task::perform(
            crate::commands::list_icons(Arc::clone(&theme)),
            move |icons| send(IconPickerMessage::Listed(Arc::clone(&theme), icons)),
        )
    }
}

fn send(message: IconPickerMessage) -> Message {
    Message::IconPicker(message)
}

#[cfg(test)]
#[path = "icon_picker_tests.rs"]
mod tests;
