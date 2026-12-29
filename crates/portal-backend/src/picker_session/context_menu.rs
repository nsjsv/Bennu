//! 右键菜单：条目上 = 复制路径、重命名、移到回收站（搜索结果还有打开所在
//! 文件夹）；空白处 = 新建文件夹、显示隐藏文件、刷新、复制当前位置的路径。回收站里只能复制路径、刷新。
//! 按右键的菜单对着按到的那一个（按在选中的一个上是选中的全部），按菜单键的对着选中的。重命名的框画在那一行里。
//!
//! 右键不是点（2026-12-23 用户：「右键 不等于 点击」）：选中的、键盘光标、分栏停在哪一栏都不动，点了菜单里的一项也不动——
//! 选中的是要交给别的程序的，复制一下别的文件的路径不该把它换掉。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use bennu_localization::tr;
use bennu_preview::formatting::invalid_entry_name_label;
use bennu_theme::icons::IconSymbol;
use file_core::validate_entry_name;
use tondo_ui::Selection;

use super::navigation::PendingLanding;
use super::{PickerLocation, PickerSession, SessionEffect};

/// 菜单里的一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuAction {
    CopyPaths,
    Rename,
    MoveToTrash,
    OpenContainingFolder,
    NewFolder,
    ToggleHidden,
    Refresh,
}

/// 画一项要的：做什么、写什么、什么图标、要不要打勾、属于哪一段（段之间画线）。
pub(crate) struct MenuItem {
    pub(crate) action: MenuAction,
    pub(crate) label: String,
    pub(crate) icon: IconSymbol,
    pub(crate) checked: bool,
    pub(crate) section: u8,
}

/// 按右键弹出的菜单对着谁；菜单收起就没有了。
#[derive(Debug, Clone)]
pub(super) struct PointedMenu {
    /// 分栏里的哪一栏；列表和大图没有。
    pub(super) lane: Option<usize>,
    /// 那一串里的哪几行；空的是按在空白处。
    pub(super) targets: Selection,
}

/// 正在改名的条目。
#[derive(Debug, Clone)]
pub(crate) struct RenameDraft {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    /// 改不成的原因（名字不合法、重名、没权限）；改名字时清掉。
    pub(crate) problem: Option<String>,
    /// 在改，等回信（防重复提交）。
    pub(crate) renaming: bool,
}

impl PickerSession {
    pub(crate) fn rename_draft(&self) -> Option<&RenameDraft> {
        self.rename_draft.as_ref()
    }

    /// 菜单此刻对着的条目；空的是对着文件夹本身。按菜单键弹出的没有按到谁：对着选中的，一个都没选时对着光标在的
    /// 那一项（选不了的也有光标）。
    fn menu_targets(&self) -> Selection {
        if let Some(pointed) = &self.pointed_menu {
            return pointed.targets.clone();
        }
        match self.selection.cursor() {
            Some(cursor) if self.selection.is_empty() => Selection::only(cursor),
            Some(_) | None => self.selection.clone(),
        }
    }

    fn menu_paths(&self) -> Vec<PathBuf> {
        let pointed = self.pointed_menu.as_ref();
        let list = pointed.map_or(self.scope_index(), |pointed| pointed.lane.unwrap_or(0));
        self.lists[list].paths(&self.menu_targets())
    }

    /// 空白处的菜单对着哪个文件夹：分栏里是按到的那一栏。
    fn menu_directory(&self) -> Option<&Path> {
        match self.pointed_menu.as_ref().and_then(|pointed| pointed.lane) {
            Some(lane) => self.columns_chain().get(lane).map(PathBuf::as_path),
            None => self.breadcrumb_directory(),
        }
    }

    /// 菜单对着的那一个，它没有选中：画的时候围一圈边。
    pub(crate) fn unselected_menu_target(&self, lane: Option<usize>) -> Option<usize> {
        let pointed = self.pointed_menu.as_ref()?;
        let row = pointed.targets.iter().next()?;
        let in_scope = lane.unwrap_or(0) == self.scope_index();
        let lit = in_scope && self.selection.contains(row);
        (pointed.lane == lane && pointed.targets.len() == 1 && !lit).then_some(row)
    }

    /// 改名框画在那一行里。
    pub(super) fn menu_action_chosen(&mut self, action: MenuAction) -> SessionEffect {
        self.rename_draft = None;
        self.menu_action(action, self.menu_paths())
    }

    pub(crate) fn menu_items(&self) -> Vec<MenuItem> {
        let targets = self.menu_targets().len();
        let item = |action, label, icon, section| MenuItem {
            action,
            label,
            icon,
            checked: false,
            section,
        };
        let in_trash = *self.location() == PickerLocation::Trash;
        let mut items = Vec::new();
        if targets == 0 {
            if self.can_create_folder() {
                items.push(item(
                    MenuAction::NewFolder,
                    tr!("New Folder"),
                    IconSymbol::FolderPlus,
                    0,
                ));
            }
            items.push(MenuItem {
                checked: self.shows_hidden(),
                ..item(
                    MenuAction::ToggleHidden,
                    tr!("Show Hidden Files"),
                    IconSymbol::Eye,
                    1,
                )
            });
            items.push(item(
                MenuAction::Refresh,
                tr!("Refresh"),
                IconSymbol::Refresh,
                1,
            ));
            if self.menu_directory().is_some() {
                items.push(item(
                    MenuAction::CopyPaths,
                    tr!("Copy Path"),
                    IconSymbol::Copy,
                    2,
                ));
            }
        } else {
            if self.location().search().is_some() && targets == 1 {
                items.push(item(
                    MenuAction::OpenContainingFolder,
                    tr!("Open Containing Folder"),
                    IconSymbol::FolderOpen,
                    0,
                ));
            }
            items.push(item(
                MenuAction::CopyPaths,
                tr!("Copy Path"),
                IconSymbol::Copy,
                1,
            ));
            if !in_trash {
                if targets == 1 {
                    items.push(item(
                        MenuAction::Rename,
                        tr!("Rename"),
                        IconSymbol::Pencil,
                        1,
                    ));
                }
                items.push(item(
                    MenuAction::MoveToTrash,
                    tr!("Move to Trash"),
                    IconSymbol::Trash,
                    2,
                ));
            }
        }
        items
    }

    fn menu_action(&mut self, action: MenuAction, paths: Vec<PathBuf>) -> SessionEffect {
        match action {
            MenuAction::CopyPaths => {
                // 空白处的菜单复制那个文件夹的路径。
                let text = if paths.is_empty() {
                    self.menu_directory()
                        .map(|directory| directory.display().to_string())
                        .unwrap_or_default()
                } else {
                    paths
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                SessionEffect::CopyText(text)
            }
            MenuAction::Rename => {
                let Some(path) = paths.into_iter().next() else {
                    return SessionEffect::None;
                };
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.rename_draft = Some(RenameDraft {
                    path,
                    name,
                    problem: None,
                    renaming: false,
                });
                SessionEffect::FocusRenameInput
            }
            MenuAction::MoveToTrash => {
                self.let_go_of(&paths);
                SessionEffect::TrashEntries(paths)
            }
            MenuAction::OpenContainingFolder => {
                let Some(path) = paths.into_iter().next() else {
                    return SessionEffect::None;
                };
                let Some(folder) = path.parent().map(Path::to_path_buf) else {
                    return SessionEffect::None;
                };
                self.land_in(folder, PendingLanding::Select(vec![path]))
            }
            MenuAction::NewFolder => {
                // 建在按到的那一栏里：建好要选中它，这一下就得停过去。
                if let Some(lane) = self.pointed_menu.as_ref().and_then(|pointed| pointed.lane) {
                    self.focus_lane(lane);
                }
                self.new_folder_started()
            }
            MenuAction::ToggleHidden => self.hidden_files_toggled(),
            MenuAction::Refresh => self.refresh_pressed(),
        }
    }

    pub(super) fn rename_name_changed(&mut self, name: String) {
        if let Some(draft) = &mut self.rename_draft {
            draft.name = name;
            draft.problem = None;
        }
    }

    pub(super) fn rename_cancelled(&mut self) {
        self.rename_draft = None;
    }

    /// 改名：名字不合法当场说；没变就收起；合法交给 main 去改（重名、没权限由改的结果说）。
    pub(super) fn rename_submitted(&mut self) -> SessionEffect {
        let Some(draft) = &mut self.rename_draft else {
            return SessionEffect::None;
        };
        if draft.renaming {
            return SessionEffect::None;
        }
        let name = draft.name.trim().to_owned();
        if draft.path.file_name() == Some(OsString::from(&name).as_os_str()) {
            self.rename_draft = None;
            return SessionEffect::None;
        }
        if let Err(reason) = validate_entry_name(std::ffi::OsStr::new(&name)) {
            draft.problem = Some(invalid_entry_name_label(reason));
            return SessionEffect::None;
        }
        draft.renaming = true;
        SessionEffect::RenameEntry {
            path: draft.path.clone(),
            name: OsString::from(name),
        }
    }

    /// 改好了：重读它所在的文件夹，读好后选中新名字的它；改不成把原因写在框里。
    pub(super) fn entry_renamed(&mut self, result: Result<PathBuf, String>) -> SessionEffect {
        match result {
            Ok(renamed) => {
                if let Some(draft) = self.rename_draft.take() {
                    self.let_go_of(&[draft.path]);
                }
                self.reread_after_change(vec![renamed])
            }
            Err(problem) => {
                if let Some(draft) = &mut self.rename_draft {
                    draft.renaming = false;
                    draft.problem = Some(problem);
                }
                SessionEffect::None
            }
        }
    }

    /// 移到回收站完了：重读；有没移成的写在侧栏的提示里。
    pub(super) fn entries_trashed(&mut self, failure: Option<String>) -> SessionEffect {
        self.sidebar.notice = failure;
        self.reread_after_change(Vec::new())
    }

    /// 改名、删除、粘贴以后重读正在看的位置和展开的文件夹（监视也会报，但这里马上要看到）；`select` 读好后选中。
    pub(super) fn reread_after_change(&mut self, select: Vec<PathBuf>) -> SessionEffect {
        let in_root = select.iter().all(|path| {
            path.parent()
                .is_some_and(|parent| self.current_directory() == Some(parent))
        });
        if !select.is_empty() && in_root {
            self.pending_landing = Some(PendingLanding::Select(select));
        }
        self.refresh_pressed()
    }
}
