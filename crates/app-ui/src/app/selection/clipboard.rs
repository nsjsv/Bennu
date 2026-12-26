use std::path::{Path, PathBuf};

use crate::task::{ask, Task, UiTask};
use crate::ui_request::{ClipboardTarget, UiRequest};
use desktop_linux::{
    parse_desktop_clipboard, ClipboardImage, DesktopClipboardContent, FileClipboardOperation,
    FileClipboardSelection,
};

use super::landing::duplicate_transfer;
use crate::app::FileBrowser;
use crate::commands::create_clipboard_file_command;
use crate::model::{
    BrowserLocation, BrowserViewMode, ClipboardBatch, DestructiveActionConfirmation,
    FileDropPrompt, LandingFolder, Message, PathBatch, PendingOperation, TransferSources,
};
use desktop_linux::FileAccess;
use file_operations::{
    new_directory_name, AdministratorChange, QueuedFileOperation, TransferAccess,
};

/// 复制路径、校验值这类纯文字。
pub(in crate::app) fn write_clipboard_text(text: String) -> Task<Message> {
    Task::write_clipboard(ClipboardTarget::Standard, text)
}

impl FileBrowser {
    pub(in crate::app) fn copy_selected(&mut self) -> Task<Message> {
        self.put_selected_on_clipboard(FileClipboardOperation::Copy)
    }

    pub(in crate::app) fn move_selected(&mut self) -> Task<Message> {
        self.put_selected_on_clipboard(FileClipboardOperation::Move)
    }

    fn put_selected_on_clipboard(&mut self, operation: FileClipboardOperation) -> Task<Message> {
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        let targets = self.operation_targets();
        if targets.is_empty() {
            return Task::none();
        }
        let batch = ClipboardBatch::new(operation, targets, self.tab_access());
        self.clipboard_batch = Some(batch.clone());
        let prepared = batch.clone();
        Task::batch([
            Task::ui(UiRequest::CopyFiles(batch)),
            Task::perform(async move { prepared.prepare() }, |()| {
                Message::ClipboardBatchPrepared
            }),
        ])
    }

    /// 活动标签里的东西以什么身份读写：以管理员身份看着的文件夹里的经 admin 后端。
    pub(in crate::app) fn tab_access(&self) -> FileAccess {
        if self.tab().location.administrator_directory().is_some() {
            FileAccess::Administrator
        } else {
            FileAccess::Own
        }
    }

    /// 「复制副本」:每个选中项在所在父目录原位复制,
    /// 目标名按共享命名规则起名;完成后由 accept_file_operation_finished 选中副本。
    pub(in crate::app) fn duplicate_selected(&mut self) -> Task<Message> {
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
                duplicate_transfer(source, &parent, self.entry_name_kind(source))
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
        let Some(directory) = self.keyboard_target_directory() else {
            return Task::none();
        };
        let sources = gather_sources_in_directory(&self.selected_paths_for_operation(), &directory);
        if sources.is_empty() {
            return Task::none();
        }
        self.preview_engine.clear_preview();
        self.renaming = None;
        // 首选名被占用时执行端原子创建并续编号（新建文件夹 2、3…），这里不查磁盘。
        self.enqueue_file_operation(QueuedFileOperation::GatherSelectionIntoNewFolder {
            directory: directory.join(new_directory_name()),
            sources,
        })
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
        if self.tab().location == BrowserLocation::Trash {
            return self.delete_selected_trash_entries();
        }
        if self.tab_access() == FileAccess::Administrator {
            return self.delete_selected_permanently();
        }
        self.trash_explicit_paths(self.outermost_selected_paths())
    }

    /// Shift+删除:跳过回收站直接永久删除,仍走破坏性操作确认框。以管理员身份看着的文件夹里
    /// 没有回收站，删除都走这里。
    pub(in crate::app) fn delete_selected_permanently(&mut self) -> Task<Message> {
        let paths = self.outermost_selected_paths();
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
        self.operation_queue.close_panel();
    }

    pub(in crate::app) fn create_directory_in(&mut self, directory: PathBuf) -> Task<Message> {
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        self.preview_engine.clear_preview();
        self.renaming = None;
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
        if self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        self.preview_engine.clear_preview();
        self.renaming = None;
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
        let Some(paste_target) = paste_target else {
            return Task::none();
        };
        let own_batch = self.clipboard_batch.clone();
        ask(UiRequest::ReadDesktopClipboard).map(move |read| {
            let content = read.and_then(|found| match found {
                Some((mime, bytes)) => {
                    parse_desktop_clipboard(&mime, bytes).map_err(|error| error.to_string())
                }
                None => Ok(None),
            });
            Message::DesktopClipboardReadFinished {
                paste_target: paste_target.clone(),
                own_batch: own_batch.clone(),
                content,
            }
        })
    }

    pub(in crate::app) fn accept_desktop_clipboard_paste(
        &mut self,
        paste_target: LandingFolder,
        own_batch: Option<ClipboardBatch>,
        content: Result<Option<DesktopClipboardContent>, String>,
    ) -> Task<Message> {
        match (content, own_batch) {
            (Ok(Some(content)), _) => self.paste_desktop_clipboard_content(paste_target, content),
            (Ok(None) | Err(_), Some(batch)) => {
                self.paste_file_clipboard_selection(paste_target, batch.selection().clone())
            }
            (Ok(None), None) => Task::none(),
            (Err(error), None) => {
                self.show_global_error(error);
                Task::none()
            }
        }
    }

    pub(in crate::app) fn accept_clipboard_file_created(
        &mut self,
        result: Result<PathBuf, String>,
    ) -> Task<Message> {
        match result {
            Ok(path) => {
                self.invalidate_list_directory_summaries_around(&PathBatch::from_iter([&path]));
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
        self.open_with = None;
        self.operation_queue.close_panel();
        self.cancel_address_editing();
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
            paths: selection.paths.into(),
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
        let target = paste_directory.join("Pasted Text.txt");
        create_clipboard_file_command(target, text.into_bytes())
    }

    fn create_clipboard_image_file(
        &mut self,
        paste_directory: PathBuf,
        image: ClipboardImage,
    ) -> Task<Message> {
        let target = paste_directory.join(format!("Screenshot.{}", image.extension));
        create_clipboard_file_command(target, image.bytes)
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

    /// 回收站和搜索结果不是目录，没有粘贴目标；以管理员身份看着的文件夹以管理员身份往里放。
    pub(crate) fn paste_target(&self) -> Option<LandingFolder> {
        if let Some(directory) = self.tab().location.administrator_directory() {
            return Some(LandingFolder {
                directory: directory.to_path_buf(),
                access: FileAccess::Administrator,
            });
        }
        let current_directory = self.tab().current_directory()?;
        Some(LandingFolder::own(
            self.keyboard_paste_directory(current_directory),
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
