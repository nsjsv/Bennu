//! 「选择图标」窗口：给属性窗口里的文件夹挑一个图标。它的状态放在属性窗口的状态里：换了目标、关了属性窗口就跟着
//! 没有，不会写到别的文件夹上。

use std::path::PathBuf;
use std::sync::Arc;

use bennu_localization::tr;
use desktop_linux::IconTheme;
use file_core::{FolderIcon, FolderStyleEdit};

use crate::app::FileBrowser;
use crate::icon_catalog::{IconCatalog, IconCategory, ShownIcons};
use crate::model::{FilePropertiesMessage, FilePropertiesState, Message};
use crate::task::Task;
use crate::tondo_windows::SideWindow;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IconPicker {
    pub(crate) icons: PickableIcons,
    pub(crate) query: String,
    /// 没有是全部。
    pub(crate) category: Option<IconCategory>,
    pub(crate) selected: Option<FolderIcon>,
    pub(crate) shown: Arc<ShownIcons>,
    /// 选中的在 `shown` 里排第几；筛掉了的没有。
    pub(crate) selected_at: Option<usize>,
    /// 选图片的对话框没开成的原因。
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
    Selected(Option<FolderIcon>),
    /// 就用它：写到文件夹上，窗口关掉。
    Chosen(FolderIcon),
    PictureRequested,
    PictureAnswered(Result<Option<PathBuf>, String>),
}

impl IconPicker {
    fn new(selected: Option<FolderIcon>) -> Self {
        Self {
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

impl FilePropertiesState {
    /// 单个文件夹现在用的图标。
    fn folder_icon(&self) -> Option<&FolderIcon> {
        let style = self.single_snapshot()?.folder_style.as_ref().ok()?;
        style.icon.as_ref()
    }
}

impl FileBrowser {
    pub(super) fn accept_icon_picker_message(
        &mut self,
        message: IconPickerMessage,
    ) -> Task<Message> {
        // 窗口已经关了，迟来的不管。
        let Some(properties) = self.properties.as_mut() else {
            return Task::none();
        };
        let Some(picker) = properties.icon_picker.as_mut() else {
            return Task::none();
        };
        match message {
            IconPickerMessage::Listed(theme, icons) => {
                // 列的时候系统又换了主题：等新的那一份。
                if self.system_icon_theme.as_ref() == Some(&theme) {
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
                properties.icon_picker = None;
                return self.edit_properties_folder_style(FolderStyleEdit::Icon(Some(icon)));
            }
            IconPickerMessage::PictureRequested => {
                picker.failure = None;
                return Task::perform(
                    crate::commands::choose_picture(tr!("Choose a Picture")),
                    |answer| send(IconPickerMessage::PictureAnswered(answer)),
                );
            }
            IconPickerMessage::PictureAnswered(Ok(None)) => {}
            IconPickerMessage::PictureAnswered(Ok(Some(picture))) => {
                return Task::done(send(IconPickerMessage::Chosen(FolderIcon::Picture(
                    picture,
                ))));
            }
            IconPickerMessage::PictureAnswered(Err(reason)) => picker.failure = Some(reason),
        }
        Task::none()
    }

    pub(super) fn open_icon_picker(&mut self) -> Task<Message> {
        let Some(properties) = self.properties.as_mut() else {
            return Task::none();
        };
        if properties.icon_picker.is_some() {
            self.raise_tondo_window(SideWindow::IconPicker);
            return Task::none();
        }
        let current = properties.folder_icon().cloned();
        properties.icon_picker = Some(IconPicker::new(current));
        self.icon_theme_wanted = true;
        self.list_pickable_icons()
    }

    /// 照系统现在的图标主题列。还没读到的，读到时（[`Message::SystemIconThemeChanged`]）再来。
    pub(in crate::app) fn list_pickable_icons(&self) -> Task<Message> {
        let picking = self
            .properties
            .as_ref()
            .is_some_and(|properties| properties.icon_picker.is_some());
        let Some(theme) = self.system_icon_theme.clone().filter(|_| picking) else {
            return Task::none();
        };
        Task::perform(
            crate::commands::list_icons(Arc::clone(&theme)),
            move |icons| send(IconPickerMessage::Listed(Arc::clone(&theme), icons)),
        )
    }

    pub(in crate::app) fn close_icon_picker(&mut self) {
        if let Some(properties) = self.properties.as_mut() {
            properties.icon_picker = None;
        }
    }
}

fn send(message: IconPickerMessage) -> Message {
    Message::FileProperties(FilePropertiesMessage::IconPicker(message))
}

#[cfg(test)]
#[path = "icon_picker_tests.rs"]
mod tests;
