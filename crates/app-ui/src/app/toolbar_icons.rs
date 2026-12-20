//! 动作、收藏设备按钮换图标：按钮上画什么、编辑时的更改图标页、用户选的图片怎么读。
//!
//! 图片走缩略图那一套（解码在沙箱里，有磁盘缓存），读成最小一档再画 16 px：选的可能是一张
//! 大照片，界面线程不碰它。读好的句柄按路径记着；读不了的画默认图标，设置留着。

use std::collections::HashMap;
use std::path::PathBuf;

use bennu_theme::icons::IconSymbol;
use bennu_ui_types::image::Handle;
use crate::task::Task;

use super::toolbar::ToolbarMessage;
use super::FileBrowser;
use crate::model::Message;
use crate::toolbar::{ToolbarBar, ToolbarIcon, ToolbarItem};

/// 缩略图最小一档就够：按钮上画 16 px，高分屏也不过 48 px。
const PICTURE_EDGE: u32 = 128;

/// 按钮上画什么：内置图标，或者用户选的图片（读好以后）。
#[derive(Debug, Clone)]
pub(crate) enum ToolbarGlyph {
    Symbol(IconSymbol),
    Picture(Handle),
}

/// 读好的图片，按路径记。
pub(crate) type ToolbarPictures = HashMap<PathBuf, Handle>;

impl FileBrowser {
    /// 换过图标的画换上的；图片还没读好、读不了时画 `default`。
    pub(crate) fn toolbar_glyph(&self, item: &ToolbarItem, default: IconSymbol) -> ToolbarGlyph {
        match self.user_config.toolbar_icons.get(item) {
            Some(ToolbarIcon::Symbol(symbol)) => ToolbarGlyph::Symbol(*symbol),
            Some(ToolbarIcon::Picture(path)) => self
                .toolbar_pictures
                .get(path)
                .map_or(ToolbarGlyph::Symbol(default), |handle| {
                    ToolbarGlyph::Picture(handle.clone())
                }),
            None => ToolbarGlyph::Symbol(default),
        }
    }

    /// 设置里有、还没读的图片排上读（启动读到设置、别的窗口改了设置时）。
    pub(super) fn read_toolbar_pictures(&self) -> Task<Message> {
        let cache_dir = self.thumbnail_cache.cache_dir().to_path_buf();
        Task::batch(
            self.user_config
                .toolbar_icons
                .pictures()
                .filter(|path| !self.toolbar_pictures.contains_key(*path))
                .map(|path| {
                    let path = path.to_path_buf();
                    Task::perform(read_picture(cache_dir.clone(), path.clone()), move |read| {
                        Message::Toolbar(ToolbarMessage::PictureRead {
                            path: path.clone(),
                            handle: read.ok(),
                        })
                    })
                })
                .collect::<Vec<_>>(),
        )
    }

    pub(super) fn accept_toolbar_picture(&mut self, path: PathBuf, handle: Option<Handle>) {
        match handle {
            Some(handle) => {
                self.toolbar_pictures.insert(path, handle);
            }
            // 文件没了、坏了：画默认图标，设置留着，文件回来下次启动又显示。
            None => tracing::warn!(
                target: "app_ui::toolbar",
                ?path,
                "a toolbar picture could not be read"
            ),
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
            editing.icon_choice = Some(item);
            editing.reset_confirmation = false;
        }
    }

    /// 挑了内置图标、恢复默认：换上、存，回到项目列表。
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

    /// 「选择图片…」：系统文件选择器选一张，读得了才换上。
    pub(super) fn choose_toolbar_picture(&self, item: ToolbarItem) -> Task<Message> {
        let cache_dir = self.thumbnail_cache.cache_dir().to_path_buf();
        Task::future(crate::commands::choose_picture(tr!("Choose a picture"))).then(move |chosen| {
            match chosen {
                Ok(Some(path)) => {
                    let item = item.clone();
                    Task::perform(read_picture(cache_dir.clone(), path.clone()), move |read| {
                        Message::Toolbar(ToolbarMessage::ChosenPictureRead {
                            item: item.clone(),
                            path: path.clone(),
                            read,
                        })
                    })
                }
                Ok(None) => Task::none(),
                Err(error) => {
                    tracing::warn!(target: "app_ui::toolbar", %error, "the picture chooser failed");
                    Task::none()
                }
            }
        })
    }

    pub(super) fn accept_chosen_toolbar_picture(
        &mut self,
        item: ToolbarItem,
        path: PathBuf,
        read: Result<Handle, String>,
    ) -> Task<Message> {
        match read {
            Ok(handle) => {
                self.toolbar_pictures.insert(path.clone(), handle);
                self.change_toolbar_icon(item, Some(ToolbarIcon::Picture(path)))
            }
            Err(error) => {
                tracing::warn!(target: "app_ui::toolbar", ?path, %error, "a chosen toolbar picture could not be read");
                self.show_global_error(tr!("This picture can't be used as an icon."));
                Task::none()
            }
        }
    }
}

async fn read_picture(cache_dir: PathBuf, path: PathBuf) -> Result<Handle, String> {
    let metadata = tokio::fs::metadata(&path)
        .await
        .map_err(|error| error.to_string())?;
    let request = thumbnails::ThumbnailRequest::new(
        &path,
        thumbnails::ThumbnailSourceMetadata {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        },
        PICTURE_EDGE,
    );
    thumbnails::load_or_generate_thumbnail(cache_dir, request)
        .await
        .map(|thumbnail| thumbnail.image_handle())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "toolbar_icons_tests.rs"]
mod tests;
