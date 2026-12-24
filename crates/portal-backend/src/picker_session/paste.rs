//! Ctrl+V：剪贴板里是文件（文件管理器里复制的）就和拖进来一样，落到它们那里；是图片（截图）就在正在看的
//! 文件夹里存成文件并选中——网页上传截图不用先存到别处再去找。名字与主程序粘贴图片同（重名续编号）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bennu_localization::tr;
use file_core::entry::FileKind;

use super::{PickerSession, SessionEffect};
use crate::picker_request::PickerKind;

/// 剪贴板里能粘贴进来的东西（main 层读好、看过是文件夹还是文件）。
#[derive(Debug, Clone)]
pub(crate) enum ClipboardOffer {
    Files(Vec<(PathBuf, FileKind)>),
    Image {
        extension: String,
        bytes: Arc<[u8]>,
    },
    Nothing,
    /// 读不了：为什么。
    Unreadable(String),
}

impl PickerSession {
    /// 剪贴板读回来了。
    pub(super) fn clipboard_read(&mut self, offer: ClipboardOffer) -> SessionEffect {
        match offer {
            ClipboardOffer::Files(items) => self.items_dropped(items),
            ClipboardOffer::Image { extension, bytes } => match self.pasted_image_folder() {
                Some(folder) => SessionEffect::SavePastedImage {
                    path: folder.join(format!("Screenshot.{extension}")),
                    bytes,
                },
                None => {
                    self.sidebar.notice = Some(tr!(
                        "To paste an image, open a folder in a window that picks files"
                    ));
                    SessionEffect::None
                }
            },
            ClipboardOffer::Nothing => {
                self.sidebar.notice = Some(tr!("The clipboard has no image or files"));
                SessionEffect::None
            }
            ClipboardOffer::Unreadable(problem) => {
                self.sidebar.notice = Some(tr!("Could not read the clipboard: %1", problem));
                SessionEffect::None
            }
        }
    }

    /// 图片存到哪：只在选文件的窗口里、正在看一个真文件夹时（保存窗、选文件夹窗口里粘贴图片没有意义）。
    fn pasted_image_folder(&self) -> Option<&Path> {
        match self.kind {
            PickerKind::OpenFile {
                directory: false, ..
            } => self.current_directory(),
            _ => None,
        }
    }

    /// 存好了：重读文件夹，读好后选中它；存不成写原因。
    pub(super) fn pasted_image_saved(&mut self, saved: Result<PathBuf, String>) -> SessionEffect {
        match saved {
            Ok(path) => self.reread_after_change(vec![path]),
            Err(problem) => {
                self.sidebar.notice = Some(tr!("Could not save the pasted image: %1", problem));
                SessionEffect::None
            }
        }
    }
}

/// 拖进来、粘贴进来的路径：看一眼是文件夹还是文件，已经没了的不算。阻塞（读文件信息）。
pub(crate) fn existing_items(paths: Vec<PathBuf>) -> Vec<(PathBuf, FileKind)> {
    paths
        .into_iter()
        .filter_map(|path| {
            let kind = if std::fs::metadata(&path).ok()?.is_dir() {
                FileKind::Directory
            } else {
                FileKind::File
            };
            Some((path, kind))
        })
        .collect()
}
