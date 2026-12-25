use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use desktop_linux::FileAccess;
use file_core::log_detail::sanitized_application_log_detail;
use file_core::{
    ArchiveCheckRequest, ArchiveCreationRequest, ArchiveExtractionRequest, ArchivePassword,
    BatchRenameItem, ConversionRequest, EntryNameKind, FileOperationControls,
    FileOperationRunState, TransferConflictStrategy, TrashRestoreEntry,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::outcome::{FileOperationOutcome, Landing};
use crate::progress::{FileOperationProgress, FileOperationProgressUpdate, TransferEntrySnapshot};
use crate::progress_rate::ProgressRate;

mod incoming;
mod retry;
use incoming::IncomingEntries;
pub use incoming::{IncomingDirectory, IncomingMember, IncomingMembers, IncomingProgress};

/// 新建、收纳时的首选名，跟界面语言；被占用时 file-core 续编号。
pub fn new_directory_name() -> String {
    tr!("New Folder")
}

pub fn new_file_name() -> String {
    tr!("New File")
}

fn record_file_operation_failure(task_id: u64, operation: &str, log_error: &str) {
    tracing::error!(
        target: "app_ui::file_operations",
        event = "file_operation_failed",
        task_id,
        operation,
        error = %log_error,
        "file operation failed"
    );
}

#[derive(Debug, Clone, PartialEq)]
pub enum QueuedFileOperation {
    Rename {
        path: PathBuf,
        new_name: OsString,
    },
    BatchRename {
        items: Vec<BatchRenameItem>,
    },
    CreateDirectory {
        parent: PathBuf,
    },
    /// 高级新建文件夹：批量创建多个目录（名字由弹窗预生成），
    /// 非空 gather_sources 在创建完成后整批移入第一个目录。
    CreateDirectories {
        parent: PathBuf,
        names: Vec<String>,
        gather_sources: Vec<PathBuf>,
    },
    /// 空文件，名字被占用时续编号（右键菜单的“新建文件”用 [`new_file_name`]）。
    CreateEmptyFile {
        parent: PathBuf,
        name: String,
    },
    Trash {
        paths: Vec<PathBuf>,
    },
    Restore {
        entries: Vec<TrashRestoreEntry>,
    },
    DeleteTrashEntries {
        entries: Vec<TrashRestoreEntry>,
    },
    DeletePermanently {
        paths: Vec<PathBuf>,
    },
    EmptyTrash,
    Copy {
        transfers: Vec<QueuedTransfer>,
    },
    /// 右键「复制副本」:与 Copy 同一条恢复管线,仅多一个
    /// 「完成后选中新副本」的收尾语义(见 selects_completed_copies)。
    Duplicate {
        transfers: Vec<QueuedTransfer>,
    },
    Move {
        transfers: Vec<QueuedTransfer>,
    },
    /// 一头或两头以管理员身份的复制、移动（见 [`TransferAccess`]）。经 GVfs 一项一项做，不走
    /// 恢复日志：下次启动不接着做（那会弹授权框），也不进撤销历史。
    AdministratorTransfer {
        kind: AdministratorTransferKind,
        transfers: Vec<QueuedTransfer>,
        access: TransferAccess,
    },
    /// 以管理员身份看着的文件夹里新建、改名、删除：经 GVfs 做，不进撤销历史，删除不进回收站。
    AdministratorChange(AdministratorChange),
    /// 用选中项新建文件夹:目录已由入队侧按命名规则起好名,
    /// 选中条目随之移入;撤销时整批还原(见 UngatherNewFolder)。
    GatherSelectionIntoNewFolder {
        directory: PathBuf,
        sources: Vec<PathBuf>,
    },
    /// 收纳与"高级新建并移入"的撤销:条目从 `directory` 移回原位,再逆序删除
    /// `created_directories`(按创建顺序)中已空的目录。
    UngatherNewFolder {
        directory: PathBuf,
        restore_targets: Vec<PathBuf>,
        created_directories: Vec<PathBuf>,
    },
    CreateSymbolicLinks {
        links: Vec<SymbolicLinkCreation>,
    },
    CreateArchive {
        request: ArchiveCreationRequest,
    },
    ExtractArchive {
        request: ArchiveExtractionRequest,
    },
    /// 检查压缩包有没有损坏：完整读一遍，什么都不写。
    CheckArchive {
        request: ArchiveCheckRequest,
    },
    /// 包内成员复制/拖出到真实目录:按成员提取落地,不覆盖既有内容。
    /// 密码只存在内存里供本次重试使用,不参与持久化。
    ExtractArchiveMembers {
        sources: Vec<PathBuf>,
        destination: PathBuf,
        password: Option<ArchivePassword>,
    },
    Convert {
        requests: Vec<ConversionRequest>,
    },
    /// 动作里的"执行命令"：依次执行，不经过 shell。不走恢复日志，程序退出后不会重跑。
    RunCommands {
        invocations: Vec<CommandInvocation>,
    },
}

/// 一次命令执行：程序、参数（已经切好、填好）、在哪个文件夹里执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandInvocation {
    pub program: OsString,
    pub arguments: Vec<OsString>,
    pub working_directory: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolicLinkCreation {
    /// 首选链接路径；被占用时执行端按"名字 2"续编号，按 `name_kind` 决定是否拆扩展名。
    pub link_path: PathBuf,
    pub name_kind: EntryNameKind,
    /// 符号链接目标一律存绝对路径。
    pub target_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdministratorChange {
    /// 「新建文件夹」，名字被占用时续编号。
    CreateDirectory {
        parent: PathBuf,
    },
    CreateEmptyFile {
        parent: PathBuf,
        name: String,
    },
    Rename {
        path: PathBuf,
        new_name: OsString,
    },
    /// 整棵删掉，不进回收站（GVfs 的 admin 后端没有回收站）。
    Delete {
        paths: Vec<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdministratorTransferKind {
    Copy,
    Move,
}

/// 复制、移动的两头各以什么身份读写。两头都是自己的走普通复制、移动，不然走
/// `AdministratorTransfer`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferAccess {
    pub sources: FileAccess,
    pub targets: FileAccess,
}

impl TransferAccess {
    pub const OWN: Self = Self {
        sources: FileAccess::Own,
        targets: FileAccess::Own,
    };

    pub fn is_own(self) -> bool {
        self == Self::OWN
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedTransfer {
    pub source: PathBuf,
    pub target: PathBuf,
    pub conflict_strategy: TransferConflictStrategy,
}

impl QueuedTransfer {
    pub fn new(source: PathBuf, target: PathBuf) -> Self {
        Self {
            source,
            target,
            conflict_strategy: TransferConflictStrategy::Fail,
        }
    }
}

impl QueuedFileOperation {
    /// 会改动回收站内容的批量操作。运行期间 UI 挂起 watcher 触发的回收站
    /// 重扫,任务终结后统一补刷一次。
    pub fn changes_trash(&self) -> bool {
        matches!(
            self,
            Self::Trash { .. }
                | Self::Restore { .. }
                | Self::DeleteTrashEntries { .. }
                | Self::EmptyTrash
        )
    }

    pub fn title(&self) -> String {
        self.title_in(bennu_localization::current_language())
    }

    pub fn title_in(&self, language: bennu_localization::UiLanguage) -> String {
        match self {
            Self::Rename { .. } => tr_in!(language, "Rename"),
            Self::BatchRename { .. } => tr_in!(language, "Batch Rename"),
            Self::CreateDirectory { .. } => tr_in!(language, "New Folder"),
            Self::CreateDirectories { .. } => tr_in!(language, "New Folders"),
            Self::CreateEmptyFile { .. } => tr_in!(language, "New File"),
            Self::Trash { .. } => tr_in!(language, "Move to Trash"),
            Self::Restore { .. } => tr_in!(language, "Restore"),
            Self::DeleteTrashEntries { .. } => tr_in!(language, "Delete Permanently"),
            Self::DeletePermanently { .. } => tr_in!(language, "Delete Permanently"),
            Self::EmptyTrash => tr_in!(language, "Empty Trash"),
            Self::Copy { .. } => tr_in!(language, "Copy"),
            Self::Duplicate { .. } => tr_in!(language, "Duplicate"),
            Self::Move { .. } => tr_in!(language, "Move"),
            Self::AdministratorTransfer {
                kind: AdministratorTransferKind::Copy,
                ..
            } => tr_in!(language, "Copy as Administrator"),
            Self::AdministratorTransfer {
                kind: AdministratorTransferKind::Move,
                ..
            } => tr_in!(language, "Move as Administrator"),
            Self::AdministratorChange(AdministratorChange::CreateDirectory { .. }) => {
                tr_in!(language, "New Folder")
            }
            Self::AdministratorChange(AdministratorChange::CreateEmptyFile { .. }) => {
                tr_in!(language, "New File")
            }
            Self::AdministratorChange(AdministratorChange::Rename { .. }) => {
                tr_in!(language, "Rename")
            }
            Self::AdministratorChange(AdministratorChange::Delete { .. }) => {
                tr_in!(language, "Delete Permanently")
            }
            Self::GatherSelectionIntoNewFolder { .. } | Self::UngatherNewFolder { .. } => {
                tr_in!(language, "New Folder with Selection")
            }
            Self::CreateSymbolicLinks { .. } => tr_in!(language, "Create Symbolic Link"),
            Self::CreateArchive { .. } => tr_in!(language, "Create Archive"),
            Self::ExtractArchive { .. } | Self::ExtractArchiveMembers { .. } => {
                tr_in!(language, "Extract Archive")
            }
            Self::CheckArchive { .. } => tr_in!(language, "Check Archive"),
            Self::Convert { .. } => tr_in!(language, "Convert Format"),
            Self::RunCommands { .. } => tr_in!(language, "Run Command"),
        }
    }

    pub fn created_path(&self) -> Option<PathBuf> {
        match self {
            Self::CreateDirectory { parent } => Some(parent.join(new_directory_name())),
            // 预览里第一个目录就是后续移入/重命名态的落点。
            Self::CreateDirectories { parent, names, .. } => {
                names.first().map(|name| parent.join(name))
            }
            Self::CreateEmptyFile { parent, name }
            | Self::AdministratorChange(AdministratorChange::CreateEmptyFile { parent, name }) => {
                Some(parent.join(name))
            }
            Self::AdministratorChange(AdministratorChange::CreateDirectory { parent }) => {
                Some(parent.join(new_directory_name()))
            }
            // 收纳文件夹在入队侧已按命名规则确定路径,完成后照常进入重命名态。
            Self::GatherSelectionIntoNewFolder { directory, .. } => Some(directory.clone()),
            _ => None,
        }
    }

    /// 「复制副本」完成后整批选中新副本;其余操作无此语义。副本名可能被复制
    /// 引擎续编号,选中按完成结果里的实际目标,不按这里的首选目标。
    pub fn selects_completed_copies(&self) -> bool {
        matches!(self, Self::Duplicate { .. })
    }

    /// 格式转换跑的外部进程不受运行状态监督，暂停了也停不住，不给按钮。
    pub fn supports_pause(&self) -> bool {
        !matches!(self, Self::Convert { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperationStatus {
    Running,
    Paused,
    Canceling,
    Failed,
    Completed,
    Canceled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperationExecutionPhase {
    /// 动手之前（复制、移动先数一遍）。`scanned_items` 是已经数过的项数。
    Preparing {
        scanned_items: usize,
    },
    Executing,
    /// 跨盘移动拷完了，等目标盘真写到盘上，写完才删源。
    Flushing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperationTerminalStatus {
    Completed,
    Failed,
    Canceled,
}

impl FileOperationStatus {
    pub fn label(self) -> String {
        match self {
            Self::Running => tr!("In Progress"),
            Self::Paused => tr!("Paused"),
            Self::Canceling => tr!("Canceling"),
            Self::Failed => tr!("Failed"),
            Self::Completed => tr!("Completed"),
            Self::Canceled => tr!("Canceled"),
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Failed | Self::Completed | Self::Canceled)
    }
}

/// 驱动报来的结束，带着已经做成的部分：完成的据此记下结果在哪，失败的据此算出重试做什么。
pub enum FileOperationFinish<'a> {
    Succeeded(&'a FileOperationOutcome),
    SucceededWithWarning(String, &'a FileOperationOutcome),
    Canceled,
    /// 出错原因和失败前已经做成的部分。
    Failed(String, &'a FileOperationOutcome),
}

pub struct FileOperationTask {
    pub id: u64,
    /// 几万项的任务不复制来复制去，驱动、收尾都共用这一份。
    pub operation: Arc<QueuedFileOperation>,
    pub status: FileOperationStatus,
    pub progress: FileOperationProgress,
    /// 最近一段的速度和剩余时间（任务行上显示）。
    pub rate: ProgressRate,
    /// 做完之后结果在哪（点任务行去看）。
    pub landing: Landing,
    /// 失败之后再试一次要做的（只做没做成的部分）；不能重试时为 `None`。
    pub retry: Option<QueuedFileOperation>,
    /// 任务入队时刻;占位行在 Modified 排序下的缺省键(≈最新)。
    pub enqueued_at: std::time::SystemTime,
    pub completion_warning: Option<String>,
    pub error: Option<String>,
    is_read: bool,
    cancel: CancellationToken,
    run_state_sender: watch::Sender<FileOperationRunState>,
    run_state_receiver: watch::Receiver<FileOperationRunState>,
    execution_phase: Option<FileOperationExecutionPhase>,
    /// 已签发驱动者(Task::stream),防止同一任务签发第二个。
    driver_running: bool,
}

impl FileOperationTask {
    pub fn status_label(&self) -> String {
        match (self.status, self.execution_phase) {
            (
                FileOperationStatus::Running,
                Some(FileOperationExecutionPhase::Preparing { scanned_items: 0 }),
            ) => tr!("Preparing"),
            (
                FileOperationStatus::Running,
                Some(FileOperationExecutionPhase::Preparing { scanned_items }),
            ) => tr!("Preparing · %1 scanned", scanned_items),
            (FileOperationStatus::Running, Some(FileOperationExecutionPhase::Flushing)) => {
                tr!("Writing to disk, then removing the originals")
            }
            _ => self.status.label(),
        }
    }

    /// 还在动手前的准备（复制、移动先数一遍）。
    pub fn is_preparing(&self) -> bool {
        matches!(
            self.execution_phase,
            Some(FileOperationExecutionPhase::Preparing { .. })
        )
    }

    /// 都拷完了，在等目标盘写完。
    pub fn is_flushing(&self) -> bool {
        self.execution_phase == Some(FileOperationExecutionPhase::Flushing)
    }

    /// 有驱动在做或在等的任务（运行、暂停、取消中）。
    fn is_active(&self) -> bool {
        !self.status.is_terminal()
    }
}

pub struct RunningFileOperation {
    pub id: u64,
    pub operation: Arc<QueuedFileOperation>,
    pub controls: FileOperationControls,
}

/// 文件操作任务。任务之间不排队：入队就开始，各有各的驱动（一个大复制不该挡住后来的小操作）；
/// 不写状态库，程序退出时由界面等它们做完。
pub struct FileOperationQueue {
    tasks: Vec<FileOperationTask>,
    next_id: u64,
    is_panel_open: bool,
    /// 复制、移动正在传入的条目（目标目录里的占位行），任务结束就去掉。
    incoming: IncomingEntries,
}

impl Default for FileOperationQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl FileOperationQueue {
    pub fn new() -> Self {
        Self {
            tasks: Vec::new(),
            next_id: 1,
            is_panel_open: false,
            incoming: IncomingEntries::default(),
        }
    }

    pub fn tasks(&self) -> &[FileOperationTask] {
        &self.tasks
    }

    /// 是否存在仍在运行(未到终态)的回收站变更类批量任务。
    pub fn has_running_trash_change_operation(&self) -> bool {
        self.tasks
            .iter()
            .any(|task| task.is_active() && task.operation.changes_trash())
    }

    pub fn is_panel_open(&self) -> bool {
        self.is_panel_open
    }

    pub fn open_panel(&mut self) {
        self.is_panel_open = true;
        for task in &mut self.tasks {
            task.is_read = true;
        }
    }

    pub fn close_panel(&mut self) {
        self.is_panel_open = false;
    }

    pub fn unread_count(&self) -> usize {
        self.tasks.iter().filter(|task| !task.is_read).count()
    }

    pub fn has_unread_warning_task(&self) -> bool {
        self.tasks
            .iter()
            .any(|task| !task.is_read && task.completion_warning.is_some())
    }

    pub fn has_unread_failed_task(&self) -> bool {
        self.tasks
            .iter()
            .any(|task| !task.is_read && task.status == FileOperationStatus::Failed)
    }

    /// 入队即开始；返回任务 id（从入队到清除不变）。
    pub fn enqueue(&mut self, operation: QueuedFileOperation) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let (run_state_sender, run_state_receiver) = watch::channel(FileOperationRunState::Running);
        self.tasks.push(FileOperationTask {
            id,
            operation: Arc::new(operation),
            status: FileOperationStatus::Running,
            progress: FileOperationProgress::pending(),
            rate: ProgressRate::default(),
            landing: Landing::Nowhere,
            retry: None,
            enqueued_at: std::time::SystemTime::now(),
            completion_warning: None,
            error: None,
            is_read: self.is_panel_open,
            cancel: CancellationToken::new(),
            run_state_sender,
            run_state_receiver,
            execution_phase: Some(FileOperationExecutionPhase::Preparing { scanned_items: 0 }),
            driver_running: false,
        });
        id
    }

    /// 测试用：第一个活跃任务的驱动句柄（正式版经 `poll_driver_launch` 签发）。
    #[cfg(any(test, feature = "test-support"))]
    pub fn active_subscription(&self) -> Option<RunningFileOperation> {
        self.tasks
            .iter()
            .find(|task| task.is_active())
            .map(FileOperationTask::running)
    }

    /// 签发驱动者:第一个运行中、取消中且尚未签发的任务。暂停的任务等恢复后再签发也一样：
    /// 驱动一开头就会停在运行状态上。
    pub fn poll_driver_launch(&mut self) -> Option<RunningFileOperation> {
        let task = self.tasks.iter_mut().find(|task| {
            !task.driver_running
                && matches!(
                    task.status,
                    FileOperationStatus::Running | FileOperationStatus::Canceling
                )
        })?;
        task.driver_running = true;
        Some(task.running())
    }

    pub fn operation(&self, id: u64) -> Option<&Arc<QueuedFileOperation>> {
        self.tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| &task.operation)
    }

    pub fn has_terminal_tasks(&self) -> bool {
        self.tasks.iter().any(|task| task.status.is_terminal())
    }

    pub fn clear_terminal_task(&mut self, id: u64) {
        self.tasks
            .retain(|task| task.id != id || !task.status.is_terminal());
    }

    pub fn clear_terminal_tasks(&mut self) {
        self.tasks.retain(|task| !task.status.is_terminal());
    }

    /// 扫描计数只在还没开始执行时生效：执行开始后迟到的计数不能把状态拉回“准备中”。
    pub fn update_scan(&mut self, id: u64, scanned_items: usize) {
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) else {
            return;
        };
        if task.status == FileOperationStatus::Running
            && matches!(
                task.execution_phase,
                Some(FileOperationExecutionPhase::Preparing { .. })
            )
        {
            task.execution_phase = Some(FileOperationExecutionPhase::Preparing { scanned_items });
        }
    }

    /// 都拷完了，开始等目标盘写完。
    pub fn start_flushing(&mut self, id: u64) {
        if let Some(task) = self
            .tasks
            .iter_mut()
            .find(|task| task.id == id && task.is_active())
        {
            task.execution_phase = Some(FileOperationExecutionPhase::Flushing);
        }
    }

    /// 只有运行中、取消中的任务收进度；暂停的冻结在当前值，终态的忽略迟到消息。
    pub fn update_progress(&mut self, id: u64, update: FileOperationProgressUpdate) {
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) else {
            return;
        };
        if !matches!(
            task.status,
            FileOperationStatus::Running | FileOperationStatus::Canceling
        ) {
            return;
        }
        task.execution_phase = Some(FileOperationExecutionPhase::Executing);
        task.progress.update(update);
        task.rate.observe(
            std::time::Instant::now(),
            task.progress.bytes().map(|(completed, _)| completed),
            task.progress.fraction(),
        );
    }

    /// 传入条目变了（执行器只报变了的）。暂停中的也收：条目在不在是事实，不像进度那样冻结显示。
    pub fn update_incoming(&mut self, id: u64, changes: Vec<TransferEntrySnapshot>) {
        let Some(task) = self
            .tasks
            .iter()
            .find(|task| task.id == id && task.is_active())
        else {
            return;
        };
        self.incoming.apply(id, task.enqueued_at, changes);
    }

    /// 正在传入 `directory` 的条目；没有时为 `None`。
    pub fn incoming(&self, directory: &Path) -> Option<&IncomingDirectory> {
        self.incoming.in_directory(directory)
    }

    /// 终态唯一的接受边界：只接受运行中、暂停、取消中的任务；未知 id、已经结束的返回 `None`。
    pub fn finish(
        &mut self,
        id: u64,
        outcome: FileOperationFinish<'_>,
    ) -> Option<FileOperationTerminalStatus> {
        let is_read = self.is_panel_open;
        let task = self
            .tasks
            .iter_mut()
            .find(|task| task.id == id && task.is_active())?;
        let was_canceling = task.status == FileOperationStatus::Canceling;
        let terminal_status = match outcome {
            FileOperationFinish::Succeeded(outcome) => {
                task.progress.mark_complete();
                task.completion_warning = None;
                task.error = None;
                task.landing = outcome.landing();
                FileOperationTerminalStatus::Completed
            }
            FileOperationFinish::SucceededWithWarning(warning, outcome) => {
                task.progress.mark_complete();
                task.completion_warning = Some(warning);
                task.error = None;
                task.landing = outcome.landing();
                FileOperationTerminalStatus::Completed
            }
            // 取消中收到的失败多半就是取消本身（底层把取消包成了自己的错误）。
            FileOperationFinish::Canceled | FileOperationFinish::Failed(..) if was_canceling => {
                task.error = None;
                FileOperationTerminalStatus::Canceled
            }
            FileOperationFinish::Canceled => {
                task.error = None;
                FileOperationTerminalStatus::Canceled
            }
            FileOperationFinish::Failed(error, done) => {
                record_file_operation_failure(
                    id,
                    &task.operation.title(),
                    &sanitized_application_log_detail(&error),
                );
                task.error = Some(error);
                task.retry = task.operation.retry_after(done);
                FileOperationTerminalStatus::Failed
            }
        };
        task.status = match terminal_status {
            FileOperationTerminalStatus::Completed => FileOperationStatus::Completed,
            FileOperationTerminalStatus::Failed => FileOperationStatus::Failed,
            FileOperationTerminalStatus::Canceled => FileOperationStatus::Canceled,
        };
        task.is_read = is_read;
        task.execution_phase = None;
        task.driver_running = false;
        self.incoming.remove_task(id);
        Some(terminal_status)
    }

    pub fn toggle_pause(&mut self, id: u64) {
        match self
            .tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.status)
        {
            Some(FileOperationStatus::Running) => self.pause(id),
            Some(FileOperationStatus::Paused) => self.resume(id),
            _ => {}
        }
    }

    /// 只停运行中的：任务要用户拿主意（目标盘放不下）时由界面调；已经停着的不动。
    pub fn pause(&mut self, id: u64) {
        if let Some(task) = self
            .tasks
            .iter_mut()
            .find(|task| task.id == id && task.status == FileOperationStatus::Running)
        {
            let _ = task.run_state_sender.send(FileOperationRunState::Paused);
            task.status = FileOperationStatus::Paused;
        }
    }

    pub fn resume(&mut self, id: u64) {
        if let Some(task) = self
            .tasks
            .iter_mut()
            .find(|task| task.id == id && task.status == FileOperationStatus::Paused)
        {
            let _ = task.run_state_sender.send(FileOperationRunState::Running);
            task.status = FileOperationStatus::Running;
            // 停着的那段不算进速度。
            task.rate.restart();
        }
    }

    /// 任务停着等用户拿主意（目标盘放不下），可窗口关了、没人能答：它就按「没人答」那条失败收尾。
    pub fn fail_unanswered(&self, id: u64) {
        if let Some(task) = self
            .tasks
            .iter()
            .find(|task| task.id == id && task.is_active())
        {
            let _ = task
                .run_state_sender
                .send(FileOperationRunState::ApplicationStopping);
        }
    }

    /// 请求取消：触发取消令牌、放开暂停，等驱动收敛后由 `finish` 进入终态。
    pub fn cancel(&mut self, id: u64) {
        let is_read = self.is_panel_open;
        if let Some(task) = self.tasks.iter_mut().find(|task| {
            task.id == id
                && matches!(
                    task.status,
                    FileOperationStatus::Running | FileOperationStatus::Paused
                )
        }) {
            task.cancel.cancel();
            let _ = task.run_state_sender.send(FileOperationRunState::Running);
            task.status = FileOperationStatus::Canceling;
            task.is_read = is_read;
        }
    }

    /// 还没做完的任务；程序退出前等它们做完。
    pub fn active_task_ids(&self) -> BTreeSet<u64> {
        self.tasks
            .iter()
            .filter(|task| task.is_active())
            .map(|task| task.id)
            .collect()
    }

    pub fn task_count(&self) -> usize {
        self.tasks.len()
    }

    /// 有任务在做、而且全都停着（暂停）：圆钮这时显示暂停。只要还有一个在跑就不算。
    pub fn active_work_is_paused(&self) -> bool {
        let mut active = self.tasks.iter().filter(|task| task.is_active()).peekable();
        active.peek().is_some() && active.all(|task| task.status == FileOperationStatus::Paused)
    }

    pub fn has_active_task(&self) -> bool {
        self.tasks.iter().any(FileOperationTask::is_active)
    }

    pub fn has_active_indeterminate_progress(&self) -> bool {
        self.tasks.iter().any(|task| {
            matches!(
                task.status,
                FileOperationStatus::Running | FileOperationStatus::Canceling
            ) && task.progress.fraction().is_none()
        })
    }

    /// 圆钮的进度：在做的任务里有比例的取平均（任务同时跑）；一个都没有比例时为 `None`。
    pub fn indicator_progress(&self) -> Option<f32> {
        let fractions = self
            .tasks
            .iter()
            .filter(|task| task.is_active())
            .filter_map(|task| task.progress.fraction());
        let (sum, count) = fractions.fold((0.0, 0_u16), |(sum, count), fraction| {
            (sum + fraction, count.saturating_add(1))
        });
        (count > 0).then(|| sum / f32::from(count))
    }
}

impl FileOperationTask {
    fn running(&self) -> RunningFileOperation {
        RunningFileOperation {
            id: self.id,
            operation: Arc::clone(&self.operation),
            controls: FileOperationControls::new(
                self.cancel.clone(),
                self.run_state_receiver.clone(),
            ),
        }
    }
}

#[cfg(test)]
mod progress_tests;
#[cfg(test)]
mod tests;
