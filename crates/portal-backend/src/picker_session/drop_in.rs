//! 从别的程序拖进来的文件（与 GTK 文件选择器同）：进到它所在的文件夹并选中它，再点确认即可；
//! 拖进来的是文件夹就进到它里面（选文件夹窗口里是选中它）。保存窗拖进文件 = 进它的文件夹、名字框
//! 填它的名字。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use file_core::entry::FileKind;

use super::navigation::PendingLanding;
use super::{PickerLocation, PickerSession, SessionEffect};
use crate::picker_request::PickerKind;

impl PickerSession {
    /// `items`：拖进来的东西和它是文件夹还是文件（拖放线程看过的）。
    pub(super) fn items_dropped(&mut self, items: Vec<(PathBuf, FileKind)>) -> SessionEffect {
        let Some((first, first_kind)) = items.first().cloned() else {
            return SessionEffect::None;
        };
        let Some(folder) = first.parent().map(Path::to_path_buf) else {
            return SessionEffect::None;
        };
        let picks_folders = matches!(
            self.kind,
            PickerKind::OpenFile {
                directory: true,
                ..
            }
        );
        if first_kind == FileKind::Directory && !picks_folders {
            return self.begin_navigation(PickerLocation::Directory(first));
        }
        if matches!(self.kind, PickerKind::SaveFile { .. }) {
            // 名字先填：进文件夹会清掉的只有选中，不动名字框。
            self.name_input = first
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.overwrite_targets.clear();
            return self.begin_navigation(PickerLocation::Directory(folder));
        }
        // 同一个文件夹里拖来的一起选中；不能多选时只选第一个。
        let wanted = if picks_folders {
            FileKind::Directory
        } else {
            FileKind::File
        };
        let mut chosen: Vec<PathBuf> = items
            .into_iter()
            .filter(|(path, kind)| *kind == wanted && path.parent() == Some(folder.as_path()))
            .map(|(path, _)| path)
            .collect();
        if !self.selects_many() {
            chosen.truncate(1);
        }
        self.land_in(folder, PendingLanding::Select(chosen))
    }

    /// 选中这些条目（还在列表里、能选的），光标落到第一个并滚进视野。
    pub(super) fn select_landed(&mut self, paths: &[PathBuf]) -> SessionEffect {
        let present: Vec<PathBuf> = self
            .scope_entries()
            .into_iter()
            .filter(|entry| paths.iter().any(|path| path == entry.path()))
            .filter(|entry| self.entry_selectable(entry))
            .map(|entry| entry.path().to_path_buf())
            .collect();
        let Some(first) = present.first().cloned() else {
            return SessionEffect::None;
        };
        self.selection.set(
            present.into_iter().collect::<HashSet<_>>(),
            Some(first.clone()),
        );
        self.reveal_cursor_on(&first)
    }
}
