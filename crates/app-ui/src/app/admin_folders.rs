//! 以管理员身份看的文件夹（`BrowserLocation::Administrator`）：经 GVfs 的 admin 后端列出来，
//! 文件拷一份只读副本再预览、交给别的程序。授权框由桌面的 polkit 授权程序弹，我们不画。
//!
//! 授权约 5 分钟有效，过了 GVfs 下一次读写又弹框，所以只在用户要的时候读（进去、刷新、改排序），
//! 不监视变化自己重列：不能让授权框在用户什么都没做时冒出来。

use std::path::{Path, PathBuf};

use crate::task::Task;
use desktop_linux::{AdminEntry, AdminEntryKind, FileAccessError};
use file_core::{
    is_dot_name, sort_entries, DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata,
    FileKind, LinkTarget, ScanOptions,
};
use file_operations::access_error_text;

use super::FileBrowser;
use crate::model::{
    empty_directory_entry_snapshot, BrowserLocation, BrowserPaneId, DirectoryCollectionPhase,
    DirectoryLoadRequest, Message, NavigationMode, PreviewState, ReadFailureReason,
};

/// 浮在窗口上的「以管理员身份打开」：点开进不去的文件夹、授权没给时问一句。不放进文件区：
/// 多栏里一栏太窄，放按钮很挤。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdminOpenPrompt {
    pub(crate) directory: PathBuf,
    pub(crate) reason: ReadFailureReason,
}

#[derive(Debug, Clone)]
pub(crate) enum AdminFolderMessage {
    /// 「以管理员身份打开」：问的框、右键菜单、地址栏里打的 `admin:///…`。
    Opened(PathBuf),
    /// 问的框上的「取消」：留在原处。
    PromptDismissed,
    /// 提醒条上的「以普通身份打开」。
    Left(PathBuf),
    Listed(
        DirectoryLoadRequest,
        Result<Vec<DirectoryEntry>, FileAccessError>,
    ),
    /// 要预览的文件拷好了副本。
    CopiedForPreview(PathBuf, Result<PathBuf, String>),
    /// 要交给别的程序的文件拷好了副本。
    CopiedForOpening(PathBuf, Result<PathBuf, String>),
}

impl FileBrowser {
    pub(super) fn handle_admin_folder_message(
        &mut self,
        message: AdminFolderMessage,
    ) -> Task<Message> {
        match message {
            AdminFolderMessage::Opened(directory) => {
                self.admin_open_prompt = None;
                self.open_as_administrator(directory, NavigationMode::RecordHistory)
            }
            AdminFolderMessage::PromptDismissed => {
                self.admin_open_prompt = None;
                Task::none()
            }
            AdminFolderMessage::Left(directory) => {
                self.navigate_to(directory, NavigationMode::RecordHistory)
            }
            AdminFolderMessage::Listed(request, listed) => {
                self.accept_administrator_listing(request, listed)
            }
            AdminFolderMessage::CopiedForPreview(source, copied) => {
                // 拷的时候已经换了要预览的文件：这份不要了。
                if self.preview_engine.preview_shown_path.as_deref() != Some(source.as_path()) {
                    return Task::none();
                }
                match copied {
                    Ok(copy) => self.open_preview_for_resolved_path(copy, FileKind::File),
                    Err(error) => {
                        self.preview_engine.preview = Some(PreviewState::Error(error));
                        Task::none()
                    }
                }
            }
            AdminFolderMessage::CopiedForOpening(source, copied) => match copied {
                Ok(copy) => {
                    crate::commands::open_file_copy_command(copy, self.terminal_emulator.clone())
                }
                Err(error) => {
                    self.show_global_error(tr!("Could not open %1: %2", source.display(), error));
                    Task::none()
                }
            },
        }
    }

    /// 问要不要以管理员身份打开 `directory`。只在活动窗格里用户点开、刷新时问；别的窗格里读不出来
    /// 只写一行字，不打断正在用的那边。
    pub(super) fn ask_to_open_as_administrator(
        &mut self,
        directory: PathBuf,
        reason: ReadFailureReason,
    ) {
        self.admin_open_prompt = Some(AdminOpenPrompt { directory, reason });
    }

    /// 活动标签以管理员身份去看 `directory`（已经在看就重读：授权被拒后再点一次）。
    pub(super) fn open_as_administrator(
        &mut self,
        directory: PathBuf,
        mode: NavigationMode,
    ) -> Task<Message> {
        let location = BrowserLocation::Administrator(directory.clone());
        let entered = if self.tab().location == location {
            Task::none()
        } else {
            self.enter_location(location, mode)
        };
        self.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Discovering;
        let pane_id = self.active_pane_id();
        Task::batch([
            entered,
            self.list_administrator_directory(pane_id, directory),
        ])
    }

    /// 重读窗格里以管理员身份看着的 `directory`；旧条目留着，结果到了整个换掉。
    pub(super) fn list_administrator_directory(
        &mut self,
        pane_id: BrowserPaneId,
        directory: PathBuf,
    ) -> Task<Message> {
        let options = self.listing_options(pane_id, &directory);
        let (request, _cancellation) = self.begin_directory_load(pane_id, directory.clone());
        Task::perform(
            async move {
                desktop_linux::list_admin_directory(directory.clone())
                    .await
                    .map(|entries| listed_entries(&directory, entries, &options))
            },
            move |listed| Message::AdminFolder(AdminFolderMessage::Listed(request, listed)),
        )
    }

    fn accept_administrator_listing(
        &mut self,
        request: DirectoryLoadRequest,
        listed: Result<Vec<DirectoryEntry>, FileAccessError>,
    ) -> Task<Message> {
        let is_active = request.pane_id == self.active_pane_id();
        let Some(pane) = self.pane_by_id_mut(request.pane_id) else {
            return Task::none();
        };
        if pane.directory_load_generation != request.generation
            || pane.tab().location.administrator_directory() != Some(request.path.as_path())
        {
            return Task::none();
        }
        pane.directory_load_cancel = None;
        let tab = pane.tab_mut();
        tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
        match listed {
            Ok(entries) => {
                tab.entries = entries.into();
                tab.retain_direct_entry_selection();
            }
            Err(error) => {
                tab.entries = empty_directory_entry_snapshot();
                tab.clear_selection();
                let reason = match error {
                    FileAccessError::NotAuthorized => ReadFailureReason::NotAuthorized,
                    // 问句自己说「以管理员身份打不开」，这里只要原因。
                    FileAccessError::Unavailable(reason) => {
                        ReadFailureReason::AdministratorFailed(reason)
                    }
                    error => ReadFailureReason::AdministratorFailed(access_error_text(error)),
                };
                tab.fail_to_read_here(reason.clone());
                if is_active {
                    self.ask_to_open_as_administrator(request.path.clone(), reason);
                }
            }
        }
        if !is_active {
            self.clamp_pane_viewports(&[request.pane_id]);
            return Task::none();
        }
        // 刚以管理员身份新建的：列出来了就进改名态，同读完普通文件夹。
        self.clamp_pane_viewports(&[request.pane_id]);
        self.look_for_awaited_entries()
    }

    /// `path` 是不是以管理员身份看着的文件夹本身或里面的条目（哪个窗格都算）。我们按路径读不了
    /// 这些，也不该在用户没要的时候经 admin 后端读（会冒授权框）：缩略图只用已有的缓存，信息栏
    /// 只显示名字，预览先拷副本。
    pub(crate) fn is_seen_as_administrator(&self, path: &Path) -> bool {
        self.panes.iter().any(|pane| {
            pane.tab()
                .location
                .administrator_directory()
                .is_some_and(|directory| directory == path || Some(directory) == path.parent())
        })
    }

    /// 预览以管理员身份看着的文件：先拷一份副本，拷好了再预览它（见 `CopiedForPreview`）。
    pub(super) fn preview_administrator_file(&mut self, path: PathBuf) -> Task<Message> {
        self.preview_engine.clear_preview();
        self.preview_engine.preview = Some(PreviewState::Loading(path.clone()));
        Task::perform(
            {
                let path = path.clone();
                async move {
                    desktop_linux::read_only_copy_of_admin_file(path)
                        .await
                        .map_err(access_error_text)
                }
            },
            move |copied| Message::AdminFolder(AdminFolderMessage::CopiedForPreview(path, copied)),
        )
    }

    /// 以管理员身份看着的文件：拷一份只读副本交给别的程序（它们读不到 admin 挂载）。
    pub(super) fn open_administrator_file(&mut self, path: PathBuf) -> Task<Message> {
        Task::perform(
            {
                let path = path.clone();
                async move {
                    desktop_linux::read_only_copy_of_admin_file(path)
                        .await
                        .map_err(access_error_text)
                }
            },
            move |copied| Message::AdminFolder(AdminFolderMessage::CopiedForOpening(path, copied)),
        )
    }
}

/// 换成和读真实目录一样的条目：隐藏的按设置滤掉，按设置排好。
fn listed_entries(
    directory: &Path,
    entries: Vec<AdminEntry>,
    options: &ScanOptions,
) -> Vec<DirectoryEntry> {
    let mut entries = entries
        .into_iter()
        .filter(|entry| options.includes_entry(directory, &entry.name, is_dot_name(&entry.name)))
        .map(|entry| directory_entry(directory, entry))
        .collect::<Vec<_>>();
    sort_entries(&mut entries, options);
    entries
}

/// 管理员服务给的种类是跟着链接看到的：链接和普通浏览一样记成 `Symlink`（排序按链接本身），
/// 指向什么放进 `link_target`。
fn directory_entry(directory: &Path, entry: AdminEntry) -> DirectoryEntry {
    let (kind, link_target) = match (entry.is_symlink, entry.kind) {
        (false, AdminEntryKind::Directory) => (FileKind::Directory, None),
        (false, AdminEntryKind::File) => (FileKind::File, None),
        (false, AdminEntryKind::BrokenSymlink | AdminEntryKind::Other) => (FileKind::Other, None),
        (true, AdminEntryKind::Directory) => (FileKind::Symlink, Some(LinkTarget::Directory)),
        (true, AdminEntryKind::File) => (FileKind::Symlink, Some(LinkTarget::File)),
        (true, AdminEntryKind::Other) => (FileKind::Symlink, Some(LinkTarget::Other)),
        (true, AdminEntryKind::BrokenSymlink) => (FileKind::Symlink, Some(LinkTarget::Missing)),
    };
    let metadata = EntryMetadata {
        filesystem_availability: DirectoryMetadataAvailability::Complete,
        identity_names_availability: DirectoryMetadataAvailability::Complete,
        len: entry.size,
        modified: entry.modified,
        readonly: entry.mode.is_some_and(|mode| mode & 0o222 == 0),
        owner_name: entry.owner,
        group_name: entry.group,
        permissions_mode: entry.mode,
        link_target,
        ..EntryMetadata::default()
    };
    DirectoryEntry::new(
        directory.join(&entry.name),
        kind,
        metadata,
        is_dot_name(&entry.name),
    )
}

#[cfg(test)]
#[path = "admin_folders_tests.rs"]
mod tests;
