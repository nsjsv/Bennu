use std::path::{Path, PathBuf};

use crate::task::{ask, Task, UiTask};
use crate::ui_request::{ClipboardFormatRead, ClipboardTarget, UiRequest};
use desktop_linux::{
    parse_desktop_clipboard, ClipboardImage, DesktopClipboardContent, FileClipboardOperation,
    FileClipboardSelection, CUT_SELECTION_MIME, DESKTOP_CLIPBOARD_MIMES, URI_LIST_MIME,
};

use crate::app::FileBrowser;
use crate::commands::create_clipboard_file_command;
use crate::model::{
    BrowserLocation, BrowserViewMode, ClipboardBatch, DestructiveActionConfirmation,
    FileDropPrompt, LandingFolder, Message, PathBatch, PendingOperation, TransferSources,
};
use desktop_linux::FileAccess;
use file_operations::{AdministratorChange, QueuedFileOperation};

fn read_format(wanted: &'static [&'static str]) -> Task<ClipboardFormatRead> {
    ask(move |reply| UiRequest::ReadClipboardFormat { wanted, reply })
}

/// 剪贴板里能粘贴成文件的东西。文件只给了地址时，是不是剪切写在另一种格式里，要再读一次。
fn read_desktop_clipboard() -> Task<Result<Option<DesktopClipboardContent>, String>> {
    read_format(&DESKTOP_CLIPBOARD_MIMES).then(|read| match read {
        Ok(Some((mime, bytes))) => {
            let addresses_only = mime == URI_LIST_MIME;
            let content = parse_desktop_clipboard(&mime, bytes).map_err(|error| error.to_string());
            match content {
                Ok(Some(DesktopClipboardContent::Files(selection))) if addresses_only => {
                    read_format(&[CUT_SELECTION_MIME]).map(move |mark| {
                        let mut selection = selection.clone();
                        if let Some((_, mark)) = mark? {
                            selection.operation = FileClipboardOperation::from_cut_selection(&mark);
                        }
                        Ok(Some(DesktopClipboardContent::Files(selection)))
                    })
                }
                content => Task::done(content),
            }
        }
        Ok(None) => Task::done(Ok(None)),
        Err(error) => Task::done(Err(error)),
    })
}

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

    /// 清空回收站，在哪按的都一样：有东西才问，空着就说一声。
    pub(in crate::app) fn ask_to_empty_trash(&mut self, has_entries: Result<bool, String>) {
        match has_entries {
            Ok(true) => self
                .request_destructive_action_confirmation(DestructiveActionConfirmation::EmptyTrash),
            Ok(false) => self.show_global_error(tr!("Trash is empty")),
            Err(error) => self.show_global_error(error),
        }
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
        self.clear_main_window_preview();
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
        self.clear_main_window_preview();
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
        read_desktop_clipboard().map(move |content| Message::DesktopClipboardReadFinished {
            paste_target: paste_target.clone(),
            content,
        })
    }

    /// 只贴剪贴板里现在有的。自己放的那批还在的话读到的就是它；读不到就是别人换掉、清空了，不能拿记着的旧的顶上，
    /// 那会把文件挪走。
    pub(in crate::app) fn accept_desktop_clipboard_paste(
        &mut self,
        paste_target: LandingFolder,
        content: Result<Option<DesktopClipboardContent>, String>,
    ) -> Task<Message> {
        match content {
            Ok(Some(content)) => self.paste_desktop_clipboard_content(paste_target, content),
            Ok(None) => Task::none(),
            Err(error) => {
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
            self.show_global_error(tr!("Answer the open dialog before dropping files"));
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
