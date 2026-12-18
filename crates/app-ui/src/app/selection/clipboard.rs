use std::path::{Path, PathBuf};

use crate::task::Task;
use desktop_linux::{
    write_desktop_clipboard_text, write_file_clipboard, ClipboardImage, DesktopClipboardContent,
    FileClipboardError, FileClipboardOperation, FileClipboardSelection,
};
use file_core::{entry_name_with_suffix, TransferConflictStrategy};

use crate::app::global_error::GlobalErrorSource;
use crate::app::paths::{self, PasteTargetMode};
use crate::app::FileBrowser;
use crate::commands::{create_clipboard_file_command, read_desktop_clipboard_command};
use crate::model::{
    BrowserLocation, BrowserViewMode, ClipboardBatch, ContextMenuState,
    DestructiveActionConfirmation, FileDropPrompt, LandingFolder, Message, PendingOperation,
    TransferConflictMode, TransferSources,
};
use desktop_linux::FileAccess;
use file_operations::{
    new_directory_name, AdministratorChange, QueuedFileOperation, QueuedTransfer, TransferAccess,
};

impl FileBrowser {
    pub(in crate::app) fn copy_selected(&mut self) -> Task<Message> {
        self.context_menu = None;
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        let paths = self.active_file_selection();
        if paths.is_empty() {
            return Task::none();
        }
        let access = self.tab_access();
        self.clipboard_batch = Some(ClipboardBatch::new(PendingOperation::Copy(
            TransferSources {
                paths: paths.clone(),
                access,
            },
        )));
        self.write_clipboard_files(&FileClipboardSelection::new(
            FileClipboardOperation::Copy,
            paths,
            access,
        ));
        Task::none()
    }

    pub(in crate::app) fn move_selected(&mut self) -> Task<Message> {
        self.context_menu = None;
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        let paths = self.active_file_selection();
        if paths.is_empty() {
            return Task::none();
        }
        let access = self.tab_access();
        self.clipboard_batch = Some(ClipboardBatch::new(PendingOperation::Move(
            TransferSources {
                paths: paths.clone(),
                access,
            },
        )));
        self.write_clipboard_files(&FileClipboardSelection::new(
            FileClipboardOperation::Move,
            paths,
            access,
        ));
        Task::none()
    }

    /// 活动标签里的东西以什么身份读写：以管理员身份看着的文件夹里的经 admin 后端。
    pub(in crate::app) fn tab_access(&self) -> FileAccess {
        if self.tab().location.administrator_directory().is_some() {
            FileAccess::Administrator
        } else {
            FileAccess::Own
        }
    }

    /// 「复制副本」(Finder Duplicate):每个选中项在所在父目录原位复制,
    /// 目标名按共享命名规则起名;完成后由 accept_file_operation_finished 选中副本。
    pub(in crate::app) fn duplicate_selected(&mut self) -> Task<Message> {
        self.context_menu = None;
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        let sources = self.active_file_selection();
        if sources.is_empty() {
            return Task::none();
        }
        let transfers = sources
            .iter()
            .map(|source| {
                let parent = self.entry_parent_directory(source);
                self.duplicate_transfer(source, &parent)
            })
            .collect::<Vec<_>>();
        // 以管理员身份看着的文件夹里：原地复制一份，同样按名字续编号。
        if self.tab_access() == FileAccess::Administrator {
            return self.enqueue_file_operation(QueuedFileOperation::AdministratorTransfer {
                kind: file_operations::AdministratorTransferKind::Copy,
                transfers,
                access: TransferAccess {
                    sources: FileAccess::Administrator,
                    targets: FileAccess::Administrator,
                },
            });
        }
        self.enqueue_file_operation(QueuedFileOperation::Duplicate { transfers })
    }

    /// 「用选中项新建文件夹」:在活动栏目录下创建「新建文件夹( 2/3…)」,
    /// 把 parent 等于该目录的选中项整批移入;跨栏选中项留在原地。
    pub(in crate::app) fn new_folder_from_selection(&mut self) -> Task<Message> {
        self.context_menu = None;
        let Some(directory) = self.keyboard_target_directory() else {
            return Task::none();
        };
        let sources = gather_sources_in_directory(&self.selected_paths_for_operation(), &directory);
        if sources.is_empty() {
            return Task::none();
        }
        self.preview_engine.clear_preview();
        self.renaming = None;
        self.drag_selection_anchor = None;
        self.cancel_file_drag_interaction();
        // 首选名被占用时执行端原子创建并续编号（新建文件夹 2、3…），这里不查磁盘。
        self.enqueue_file_operation(QueuedFileOperation::GatherSelectionIntoNewFolder {
            directory: directory.join(new_directory_name()),
            sources,
        })
    }

    /// 副本传输：首选名 `名字副本(.扩展名)`（英文界面 `名字 copy`，同访达），策略
    /// `KeepBoth`——首选名被占用时由复制引擎续编号（`名字副本 2`），界面不查磁盘。
    /// 复制副本与同目录拖放副本共用。
    pub(in crate::app) fn duplicate_transfer(
        &self,
        source: &Path,
        parent: &Path,
    ) -> QueuedTransfer {
        let name = source
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("item"));
        let preferred = entry_name_with_suffix(name, self.entry_name_kind(source), &tr!(" copy"));
        QueuedTransfer {
            conflict_strategy: TransferConflictStrategy::KeepBoth,
            ..QueuedTransfer::new(source.to_path_buf(), parent.join(preferred))
        }
    }

    /// 键盘命令（用选中项新建、新建文件夹 / 文件、在此处打开终端）作用的目录:与
    /// keyboard_paste_directory 同源的「活动栏」语义,多栏取聚焦已渲染栏,列表/图标视图
    /// 就是当前目录。
    pub(in crate::app) fn keyboard_target_directory(&self) -> Option<PathBuf> {
        let current_directory = self.tab().current_directory()?;
        if self.tab().view_mode() != BrowserViewMode::Columns {
            return Some(current_directory.to_path_buf());
        }
        self.focused_rendered_column_directory()
            .or_else(|| self.tab().deepest_open_column_directory.clone())
            .or_else(|| Some(current_directory.to_path_buf()))
    }

    pub(in crate::app) fn trash_selected(&mut self) -> Task<Message> {
        self.context_menu = None;
        if self.tab().location == BrowserLocation::Trash {
            return self.delete_selected_trash_entries();
        }
        if self.tab_access() == FileAccess::Administrator {
            return self.delete_selected_permanently();
        }
        self.trash_explicit_paths(self.active_file_selection())
    }

    /// Shift+删除:跳过回收站直接永久删除,仍走破坏性操作确认框。以管理员身份看着的文件夹里
    /// 没有回收站，删除都走这里。
    pub(in crate::app) fn delete_selected_permanently(&mut self) -> Task<Message> {
        self.context_menu = None;
        let paths = self.active_file_selection();
        if paths.is_empty() {
            return Task::none();
        }
        let confirmation = match self.tab_access() {
            FileAccess::Own => DestructiveActionConfirmation::DeletePermanently { paths },
            FileAccess::Administrator => {
                DestructiveActionConfirmation::DeleteAsAdministrator { paths }
            }
        };
        self.request_destructive_action_confirmation(confirmation);
        Task::none()
    }

    pub(in crate::app) fn trash_explicit_paths(&mut self, paths: Vec<PathBuf>) -> Task<Message> {
        self.context_menu = None;
        if paths.is_empty() {
            return Task::none();
        }
        let (remote_paths, local_paths): (Vec<_>, Vec<_>) = paths
            .into_iter()
            .partition(|path| self.path_is_remote_mount(path));
        match (remote_paths.is_empty(), local_paths.is_empty()) {
            (true, false) => {
                self.enqueue_file_operation(QueuedFileOperation::Trash { paths: local_paths })
            }
            (false, true) => {
                self.request_destructive_action_confirmation(
                    DestructiveActionConfirmation::DeletePermanently {
                        paths: remote_paths,
                    },
                );
                Task::none()
            }
            (false, false) => {
                self.show_global_error(tr!(
                    "Delete local and remote items separately so local files can use Trash"
                ));
                Task::none()
            }
            (true, true) => Task::none(),
        }
    }

    pub(in crate::app) fn restore_selected(&mut self) -> Task<Message> {
        self.context_menu = None;
        if self.tab().location != BrowserLocation::Trash {
            return Task::none();
        }

        let entries = self.selected_trash_entries_for_operation();
        if entries.is_empty() {
            Task::none()
        } else {
            self.enqueue_file_operation(QueuedFileOperation::Restore { entries })
        }
    }

    fn delete_selected_trash_entries(&mut self) -> Task<Message> {
        let entries = self.selected_trash_entries_for_operation();
        if entries.is_empty() {
            Task::none()
        } else {
            self.request_destructive_action_confirmation(
                DestructiveActionConfirmation::DeleteTrashEntries { entries },
            );
            Task::none()
        }
    }

    pub(in crate::app) fn empty_trash_requested(&mut self) -> Task<Message> {
        self.context_menu = None;
        if self.tab().location != BrowserLocation::Trash || self.tab().trash_entries.is_empty() {
            return Task::none();
        }
        self.request_destructive_action_confirmation(DestructiveActionConfirmation::EmptyTrash);
        Task::none()
    }

    pub(in crate::app) fn confirm_destructive_action(&mut self) -> Task<Message> {
        let Some(confirmation) = self.destructive_action_confirmation.take() else {
            return Task::none();
        };

        match confirmation {
            DestructiveActionConfirmation::DeleteTrashEntries { entries } => {
                if entries.is_empty() {
                    Task::none()
                } else {
                    self.enqueue_file_operation(QueuedFileOperation::DeleteTrashEntries { entries })
                }
            }
            DestructiveActionConfirmation::DeletePermanently { paths }
            | DestructiveActionConfirmation::DeleteUntrashable { paths } => {
                if paths.is_empty() {
                    Task::none()
                } else {
                    self.enqueue_file_operation(QueuedFileOperation::DeletePermanently { paths })
                }
            }
            DestructiveActionConfirmation::DeleteAsAdministrator { paths } => {
                if paths.is_empty() {
                    Task::none()
                } else {
                    self.enqueue_file_operation(QueuedFileOperation::AdministratorChange(
                        AdministratorChange::Delete { paths },
                    ))
                }
            }
            DestructiveActionConfirmation::EmptyTrash => {
                self.enqueue_file_operation(QueuedFileOperation::EmptyTrash)
            }
        }
    }

    pub(in crate::app) fn cancel_destructive_action(&mut self) -> Task<Message> {
        self.destructive_action_confirmation = None;
        Task::none()
    }

    pub(in crate::app) fn request_destructive_action_confirmation(
        &mut self,
        confirmation: DestructiveActionConfirmation,
    ) {
        self.destructive_action_confirmation = Some(confirmation);
        self.transfer_conflict = None;
        self.context_menu = None;
        self.operation_queue.close_panel();
    }

    pub(in crate::app) fn create_directory_in(&mut self, directory: PathBuf) -> Task<Message> {
        self.context_menu = None;
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        self.preview_engine.clear_preview();
        self.renaming = None;
        self.drag_selection_anchor = None;
        self.cancel_file_drag_interaction();
        self.enqueue_file_operation(match self.access_in_tab(&directory) {
            FileAccess::Own => QueuedFileOperation::CreateDirectory { parent: directory },
            FileAccess::Administrator => {
                QueuedFileOperation::AdministratorChange(AdministratorChange::CreateDirectory {
                    parent: directory,
                })
            }
        })
    }

    /// 在活动标签里往 `directory` 写以什么身份：它正是以管理员身份看着的文件夹时以管理员身份
    /// （那样的标签里没有别的文件夹：不分栏、不展开）。
    pub(in crate::app) fn access_in_tab(&self, directory: &Path) -> FileAccess {
        if self.tab().location.administrator_directory() == Some(directory) {
            FileAccess::Administrator
        } else {
            FileAccess::Own
        }
    }

    /// 新建、粘贴这类往「这里」写的快捷键的落点：多栏是活动栏，以管理员身份看着时是那个文件夹。
    pub(in crate::app) fn keyboard_creation_directory(&self) -> Option<PathBuf> {
        self.tab()
            .location
            .administrator_directory()
            .map(Path::to_path_buf)
            .or_else(|| self.keyboard_target_directory())
    }

    pub(in crate::app) fn create_empty_file_in(&mut self, directory: PathBuf) -> Task<Message> {
        self.context_menu = None;
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        self.preview_engine.clear_preview();
        self.renaming = None;
        self.drag_selection_anchor = None;
        self.cancel_file_drag_interaction();
        let name = file_operations::new_file_name();
        self.enqueue_file_operation(match self.access_in_tab(&directory) {
            FileAccess::Own => QueuedFileOperation::CreateEmptyFile {
                parent: directory,
                name,
            },
            FileAccess::Administrator => {
                QueuedFileOperation::AdministratorChange(AdministratorChange::CreateEmptyFile {
                    parent: directory,
                    name,
                })
            }
        })
    }

    pub(in crate::app) fn paste_pending(&mut self) -> Task<Message> {
        let paste_target = self.paste_target();
        self.context_menu = None;
        let Some(paste_target) = paste_target else {
            return Task::none();
        };
        let batch = self
            .clipboard_batch
            .as_ref()
            .map(|batch| batch.operation().clone());
        read_desktop_clipboard_command(self.desktop_clipboard().cloned(), paste_target, batch)
    }

    fn write_clipboard_files(&mut self, selection: &FileClipboardSelection) {
        let written = match self.desktop_clipboard() {
            Some(clipboard) => write_file_clipboard(clipboard, selection),
            None => Err(FileClipboardError::Unavailable),
        };
        self.report_clipboard_write(written);
    }

    /// 复制路径、校验值这类纯文字。
    pub(in crate::app) fn write_clipboard_text(&mut self, text: String) {
        let written = match self.desktop_clipboard() {
            Some(clipboard) => write_desktop_clipboard_text(clipboard, text),
            None => Err(FileClipboardError::Unavailable),
        };
        self.report_clipboard_write(written);
    }

    /// 放成了撤掉上次没放成的提示，没放成显示出来。
    fn report_clipboard_write(&mut self, written: Result<(), FileClipboardError>) {
        match written {
            Ok(()) => self.retract_global_error(GlobalErrorSource::ClipboardWrite),
            Err(error) => {
                self.show_global_error_from(GlobalErrorSource::ClipboardWrite, error.to_string())
            }
        }
    }

    pub(in crate::app) fn accept_desktop_clipboard_paste(
        &mut self,
        paste_target: LandingFolder,
        fallback_operation: Option<PendingOperation>,
        content: Result<Option<DesktopClipboardContent>, String>,
    ) -> Task<Message> {
        match content {
            Ok(Some(content)) => self.paste_desktop_clipboard_content(paste_target, content),
            Ok(None) => self.paste_optional_operation(paste_target, fallback_operation),
            Err(error) => {
                if fallback_operation.is_some() {
                    self.paste_optional_operation(paste_target, fallback_operation)
                } else {
                    self.show_global_error(error);
                    Task::none()
                }
            }
        }
    }

    pub(in crate::app) fn accept_clipboard_file_created(
        &mut self,
        result: Result<PathBuf, String>,
    ) -> Task<Message> {
        match result {
            Ok(path) => {
                self.invalidate_list_directory_summary_subtree_and_ancestor_chain(&path);
                self.clear_transient_interaction_state();
                self.reload_pane(self.active_pane_id())
            }
            Err(error) => {
                self.show_global_error(error);
                Task::none()
            }
        }
    }

    pub(super) fn request_file_drop_prompt(
        &mut self,
        paste_target: LandingFolder,
        paths: Vec<PathBuf>,
    ) -> Task<Message> {
        if paths.is_empty() {
            return Task::none();
        }
        if self.destructive_action_confirmation.is_some()
            || self.file_drop_prompt.is_some()
            || self.transfer_conflict.is_some()
        {
            self.show_global_error(tr!(
                "Finish the current file operation prompt before dropping files"
            ));
            return Task::none();
        }
        self.context_menu = None;
        self.open_with = None;
        self.operation_queue.close_panel();
        let _ = self.cancel_address_editing();
        self.file_drop_prompt = Some(FileDropPrompt {
            paste_directory: paste_target.directory,
            access: paste_target.access,
            paths,
        });
        Task::none()
    }

    pub(in crate::app) fn apply_file_drop_operation(
        &mut self,
        operation: FileClipboardOperation,
    ) -> Task<Message> {
        let Some(prompt) = self.file_drop_prompt.take() else {
            return Task::none();
        };
        self.paste_file_clipboard_selection(
            LandingFolder {
                directory: prompt.paste_directory,
                access: prompt.access,
            },
            FileClipboardSelection::new(operation, prompt.paths, FileAccess::Own),
        )
    }

    pub(in crate::app) fn cancel_file_drop(&mut self) -> Task<Message> {
        self.file_drop_prompt = None;
        Task::none()
    }

    fn paste_desktop_clipboard_content(
        &mut self,
        paste_target: LandingFolder,
        content: DesktopClipboardContent,
    ) -> Task<Message> {
        match content {
            DesktopClipboardContent::Files(selection) => {
                self.paste_file_clipboard_selection(paste_target, selection)
            }
            DesktopClipboardContent::Text(text) => {
                self.create_clipboard_text_file(paste_target.directory, text)
            }
            DesktopClipboardContent::Image(image) => {
                self.create_clipboard_image_file(paste_target.directory, image)
            }
        }
    }

    fn paste_file_clipboard_selection(
        &mut self,
        paste_target: LandingFolder,
        selection: FileClipboardSelection,
    ) -> Task<Message> {
        let sources = TransferSources {
            paths: selection.paths,
            access: selection.access,
        };
        let operation = match selection.operation {
            FileClipboardOperation::Copy => PendingOperation::Copy(sources),
            FileClipboardOperation::Move => PendingOperation::Move(sources),
        };
        self.paste_operation(paste_target, operation)
    }

    fn create_clipboard_text_file(
        &mut self,
        paste_directory: PathBuf,
        text: String,
    ) -> Task<Message> {
        self.context_menu = None;
        let target = paste_directory.join("Pasted Text.txt");
        create_clipboard_file_command(target, text.into_bytes())
    }

    fn create_clipboard_image_file(
        &mut self,
        paste_directory: PathBuf,
        image: ClipboardImage,
    ) -> Task<Message> {
        self.context_menu = None;
        let target = paste_directory.join(format!("Screenshot.{}", image.extension));
        create_clipboard_file_command(target, image.bytes)
    }

    fn paste_optional_operation(
        &mut self,
        paste_target: LandingFolder,
        operation: Option<PendingOperation>,
    ) -> Task<Message> {
        let Some(operation) = operation else {
            return Task::none();
        };
        self.paste_operation(paste_target, operation)
    }

    /// 粘贴落地唯一入口(桌面剪贴板/内部待粘贴共用):落地后，移动消耗掉剪切状态。
    pub(super) fn paste_operation(
        &mut self,
        paste_target: LandingFolder,
        operation: PendingOperation,
    ) -> Task<Message> {
        let consumes_cut = matches!(operation, PendingOperation::Move(_));
        let Some(landing) = self.land_operation_in(paste_target, operation) else {
            return Task::none();
        };
        if consumes_cut {
            self.clipboard_batch = None;
        }
        landing
    }

    /// 把一组复制 / 移动落到某个文件夹：包内只读门控与源拆分在此收口(包内源走提取)，
    /// 冲突询问随后。粘贴和“复制 / 移动到另一侧”共用；不碰剪贴板状态。目标在包内时
    /// 什么都不做，返回 None。有一头以管理员身份时整批经 GVfs（包里的、包内目标都不会出现：
    /// 以管理员身份看不了包里面）。
    pub(in crate::app) fn land_operation_in(
        &mut self,
        paste_target: LandingFolder,
        operation: PendingOperation,
    ) -> Option<Task<Message>> {
        let (mode, sources) = match operation {
            PendingOperation::Copy(sources) => (TransferConflictMode::Copy, sources),
            PendingOperation::Move(sources) => (TransferConflictMode::Move, sources),
        };
        let access = TransferAccess {
            sources: sources.access,
            targets: paste_target.access,
        };
        if !access.is_own() {
            let transfers = match mode {
                TransferConflictMode::Copy => paths::transfers_into_directory(
                    &paste_target.directory,
                    &sources.paths,
                    PasteTargetMode::Copy,
                ),
                TransferConflictMode::Move => {
                    move_paste_transfers(&paste_target.directory, &sources.paths)
                }
            };
            return Some(if transfers.is_empty() {
                Task::none()
            } else {
                self.enqueue_or_confirm_transfers(mode, access, transfers)
            });
        }
        let paste_directory = paste_target.directory;
        let operation = match mode {
            TransferConflictMode::Copy => PendingOperation::Copy(sources),
            TransferConflictMode::Move => PendingOperation::Move(sources),
        };
        // 包内只读：目标在包内时粘贴语义不成立，直接吞掉。
        if file_core::archive_path_identity(&paste_directory)
            != file_core::ArchivePathIdentity::RealFile
        {
            return None;
        }
        let (mode, transfers, archive_members) = match operation {
            PendingOperation::Copy(sources) => {
                let (archive_sources, real_sources) = split_archive_member_sources(sources.paths);
                let members = (!archive_sources.is_empty()).then(|| {
                    QueuedFileOperation::ExtractArchiveMembers {
                        sources: archive_sources,
                        destination: paste_directory.clone(),
                        // 首次入队不带密码:密码错误分类后由弹窗通道补齐重试。
                        password: None,
                    }
                });
                let transfers = paths::transfers_into_directory(
                    &paste_directory,
                    &real_sources,
                    PasteTargetMode::Copy,
                );
                (TransferConflictMode::Copy, transfers, members)
            }
            PendingOperation::Move(sources) => {
                // 包内不可写，「移动」里的包内源降级为提取(复制后源无法删除)。
                let (archive_sources, real_sources) = split_archive_member_sources(sources.paths);
                let members = (!archive_sources.is_empty()).then(|| {
                    QueuedFileOperation::ExtractArchiveMembers {
                        sources: archive_sources,
                        destination: paste_directory.clone(),
                        // 首次入队不带密码:密码错误分类后由弹窗通道补齐重试。
                        password: None,
                    }
                });
                let transfers = move_paste_transfers(&paste_directory, &real_sources);
                (TransferConflictMode::Move, transfers, members)
            }
        };

        let mut commands = Vec::new();
        if let Some(members) = archive_members {
            commands.push(self.enqueue_file_operation(members));
        }
        if !transfers.is_empty() {
            commands.push(self.enqueue_or_confirm_transfers(mode, TransferAccess::OWN, transfers));
        }
        Some(Task::batch(commands))
    }

    /// 回收站和搜索结果不是目录，没有粘贴目标；以管理员身份看着的文件夹以管理员身份往里放。
    pub(in crate::app) fn paste_target(&self) -> Option<LandingFolder> {
        if let Some(directory) = self.tab().location.administrator_directory() {
            return Some(LandingFolder {
                directory: directory.to_path_buf(),
                access: FileAccess::Administrator,
            });
        }
        let current_directory = self.tab().current_directory()?;
        Some(LandingFolder::own(
            self.context_menu
                .as_ref()
                .and_then(ContextMenuState::paste_directory)
                .cloned()
                .unwrap_or_else(|| self.keyboard_paste_directory(current_directory)),
        ))
    }

    /// Cmd+V 的目的地:多栏视图贴进"活动栏"(聚焦且已渲染的那一栏),不看指针悬停;
    /// 无聚焦时回退最深打开栏,再回退当前目录。列表/图标单目录,悬停父目录即当前目录。
    fn keyboard_paste_directory(&self, current_directory: &Path) -> PathBuf {
        if self.tab().view_mode() != BrowserViewMode::Columns {
            return self
                .cursor_paste_directory
                .clone()
                .unwrap_or_else(|| current_directory.to_path_buf());
        }
        self.focused_rendered_column_directory()
            .or_else(|| self.tab().deepest_open_column_directory.clone())
            .unwrap_or_else(|| current_directory.to_path_buf())
    }
}

/// 只收纳「parent 等于目标目录」的选中项;parent 不一致的跨栏选中项留在原地。
pub(in crate::app) fn gather_sources_in_directory(
    selected: &[PathBuf],
    directory: &Path,
) -> Vec<PathBuf> {
    selected
        .iter()
        .filter(|path| path.parent() == Some(directory))
        .cloned()
        .collect()
}

/// 把粘贴源拆成「包内成员」与「真实路径」两组；包内成员走提取管线。
/// 归档文件本身(BrowsingRoot)作为源就是磁盘上的文件，复制/移动的是包本体，
/// 不是包里的内容。拖拽落地(drag.rs)复用同一拆分，不在拖拽侧复刻判定。
pub(super) fn split_archive_member_sources(sources: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut membership = file_core::ArchiveMembership::default();
    sources
        .into_iter()
        .partition(|source| membership.is_inside(source))
}

/// 粘贴移动的目标计算:与拖拽落地共用同一空操作不变量(源等于落点、
/// 落入自身子树、已在落点目录),空操作源逐个跳过,而不是入队后由
/// 传输引擎报错。pub(super):拖拽移动落地(drag.rs)与测试模块直接
/// 消费同一计算,不在拖拽侧重写。
pub(super) fn move_paste_transfers(
    paste_directory: &Path,
    sources: &[PathBuf],
) -> Vec<QueuedTransfer> {
    paths::transfers_into_directory(paste_directory, sources, PasteTargetMode::Move)
        .into_iter()
        .filter(|transfer| !paths::move_is_no_op(&transfer.source, paste_directory))
        .collect()
}
