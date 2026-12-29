//! 新建文件夹（保存窗、选文件夹窗）：顶栏按钮或 Ctrl+Shift+N 打开一个小框，
//! 预填不重名的「新建文件夹」；建好直接进去。建在当前文件夹（多栏 = 焦点栏文件夹），回收站里不能建。

use bennu_localization::io_error_text;
use std::ffi::OsStr;
use std::path::PathBuf;

use bennu_localization::tr;
use bennu_preview::formatting::invalid_entry_name_label;
use file_core::{entry_name_candidates, validate_entry_name, EntryNameKind};

use super::{PickerLocation, PickerSession, SessionEffect};
use crate::picker_request::PickerKind;

/// 正在起名的新文件夹。
#[derive(Debug, Clone)]
pub(crate) struct NewFolderDraft {
    pub(crate) name: String,
    /// 不能用这个名字的原因（非法、已存在、没权限）；改名字时清掉。
    pub(crate) problem: Option<String>,
    /// 正在建，等回信（防重复提交）。
    pub(crate) creating: bool,
}

impl PickerSession {
    /// 这种窗口有没有新建文件夹：保存、选文件夹有；选文件没有。
    pub(crate) fn offers_new_folder(&self) -> bool {
        matches!(
            self.kind,
            PickerKind::SaveFile { .. }
                | PickerKind::SaveFiles { .. }
                | PickerKind::OpenFile {
                    directory: true,
                    ..
                }
        )
    }

    /// 现在能建：窗口有这个功能，并且在真的文件夹里（回收站不是）。
    pub(crate) fn can_create_folder(&self) -> bool {
        self.offers_new_folder() && self.target_directory().is_some()
    }

    pub(crate) fn new_folder_draft(&self) -> Option<&NewFolderDraft> {
        self.new_folder.as_ref()
    }

    /// 打开起名框：预填第一个不和当前文件夹里条目重名的「新建文件夹」「新建文件夹 2」……
    pub(super) fn new_folder_started(&mut self) -> SessionEffect {
        if !self.can_create_folder() {
            return SessionEffect::None;
        }
        let base = tr!("New Folder");
        let taken = |candidate: &OsStr| {
            self.scope_entries()
                .iter()
                .any(|entry| entry.name() == candidate)
        };
        let name = entry_name_candidates(OsStr::new(&base), EntryNameKind::Directory)
            .find(|candidate| !taken(candidate))
            .map_or(base.clone(), |candidate| {
                candidate.to_string_lossy().into_owned()
            });
        self.new_folder = Some(NewFolderDraft {
            name,
            problem: None,
            creating: false,
        });
        SessionEffect::FocusNewFolderName
    }

    pub(super) fn new_folder_name_changed(&mut self, name: String) {
        if let Some(draft) = &mut self.new_folder {
            draft.name = name;
            draft.problem = None;
        }
    }

    pub(super) fn new_folder_cancelled(&mut self) {
        self.new_folder = None;
    }

    /// 创建：名字不合法当场说；合法就交给 main 去建（已存在、没权限等由建的结果说）。
    pub(super) fn new_folder_submitted(&mut self) -> SessionEffect {
        let Some(directory) = self.target_directory().map(PathBuf::from) else {
            return SessionEffect::None;
        };
        let Some(draft) = &mut self.new_folder else {
            return SessionEffect::None;
        };
        if draft.creating {
            return SessionEffect::None;
        }
        let name = draft.name.trim().to_owned();
        if let Err(reason) = validate_entry_name(OsStr::new(&name)) {
            draft.problem = Some(invalid_entry_name_label(reason));
            return SessionEffect::None;
        }
        draft.creating = true;
        SessionEffect::CreateFolder(directory.join(name))
    }

    /// 建好就进去；建不成把原因写在框里。
    pub(super) fn new_folder_created(&mut self, result: Result<PathBuf, String>) -> SessionEffect {
        match result {
            Ok(folder) => {
                self.new_folder = None;
                self.begin_navigation(PickerLocation::Directory(folder))
            }
            Err(problem) => {
                if let Some(draft) = &mut self.new_folder {
                    draft.creating = false;
                    draft.problem = Some(problem);
                }
                SessionEffect::None
            }
        }
    }
}

/// 在磁盘上建（main 层调用）：同名已存在不覆盖，报原因。
pub(crate) async fn create_folder(path: PathBuf) -> Result<PathBuf, String> {
    match tokio::fs::create_dir(&path).await {
        Ok(()) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(tr!("A file or folder with this name already exists."))
        }
        Err(error) => Err(io_error_text(&error)),
    }
}
