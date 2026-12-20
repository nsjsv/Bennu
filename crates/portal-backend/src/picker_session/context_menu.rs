//! 右键菜单（GTK、KDE 文件对话框都有）：条目上 = 复制路径、重命名、移到回收站（搜索结果还有打开所在
//! 文件夹）；空白处 = 新建文件夹、显示隐藏文件、刷新、复制当前位置的路径。回收站里只能复制路径、刷新。
//! 菜单对着选中的条目；重命名的框画在那一行里。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use bennu_localization::tr;
use bennu_preview::formatting::invalid_entry_name_label;
use bennu_theme::icons::IconSymbol;
use file_core::validate_entry_name;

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

#[derive(Debug, Clone, PartialEq)]
enum MenuTarget {
    /// 右键时选中的条目（右键点的那个一定在里面）。
    Entries(Vec<PathBuf>),
    Blank,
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

    /// Tondo 版：列表右键时先认好选中，菜单照选中的出（选中的条目；没选中但光标落在选不了的那一项上，
    /// 对着它；都没有就是空白处）。
    pub(crate) fn selection_menu_items(&self) -> Vec<MenuItem> {
        self.menu_items(&self.selection_menu_target())
    }

    fn selection_menu_target(&self) -> MenuTarget {
        let selected = self.selected_paths();
        if !selected.is_empty() {
            return MenuTarget::Entries(selected);
        }
        match self.cursor_path() {
            Some(cursor) => MenuTarget::Entries(vec![cursor.to_path_buf()]),
            None => MenuTarget::Blank,
        }
    }

    /// 菜单点了一项：对着此刻的选中做（菜单开着时选中不会变）。改名框画在那一行里。
    pub(super) fn selection_action_chosen(&mut self, action: MenuAction) -> SessionEffect {
        self.rename_draft = None;
        let paths = match self.selection_menu_target() {
            MenuTarget::Entries(paths) => paths,
            MenuTarget::Blank => Vec::new(),
        };
        self.menu_action(action, paths)
    }

    fn menu_items(&self, target: &MenuTarget) -> Vec<MenuItem> {
        let item = |action, label, icon, section| MenuItem {
            action,
            label,
            icon,
            checked: false,
            section,
        };
        let in_trash = *self.location() == PickerLocation::Trash;
        let mut items = Vec::new();
        match target {
            MenuTarget::Entries(paths) => {
                if self.location().search().is_some() && paths.len() == 1 {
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
                    if paths.len() == 1 {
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
            MenuTarget::Blank => {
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
                if self.breadcrumb_directory().is_some() {
                    items.push(item(
                        MenuAction::CopyPaths,
                        tr!("Copy Path"),
                        IconSymbol::Copy,
                        2,
                    ));
                }
            }
        }
        items
    }

    fn menu_action(&mut self, action: MenuAction, paths: Vec<PathBuf>) -> SessionEffect {
        match action {
            MenuAction::CopyPaths => {
                // 空白处的菜单复制正在看的文件夹的路径。
                let text = if paths.is_empty() {
                    self.breadcrumb_directory()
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
            MenuAction::MoveToTrash => SessionEffect::TrashEntries(paths),
            MenuAction::OpenContainingFolder => {
                let Some(path) = paths.into_iter().next() else {
                    return SessionEffect::None;
                };
                let Some(folder) = path.parent().map(Path::to_path_buf) else {
                    return SessionEffect::None;
                };
                self.land_in(folder, PendingLanding::Select(vec![path]))
            }
            MenuAction::NewFolder => self.new_folder_started(),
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
                self.rename_draft = None;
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
