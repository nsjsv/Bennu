//! 队列里的一件事：复制、移动、改名、压缩……和要它做什么。

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use desktop_linux::FileAccess;
use file_core::{
    ArchiveCheckRequest, ArchiveCreationRequest, ArchiveExtractionRequest, ArchivePassword,
    BatchRenameItem, ConversionRequest, EntryNameKind, FileTagChange, TagChange,
    TransferConflictStrategy, TrashRestoreEntry,
};

use super::new_directory_name;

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
    /// 往里放东西之前备好文件夹：从外到里建缺的这几级（最后一个是要放进去的），轮到它做时已经有了就用现成的，
    /// 不另起名字。
    MakeMissingDirectories {
        directories: Vec<PathBuf>,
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
    /// 改一批文件的标签。
    ChangeTags {
        paths: Arc<[PathBuf]>,
        change: TagChange,
    },
    /// 把记着的改动再做一遍（撤销、重做标签改动）。
    ReplayTags {
        changes: Vec<FileTagChange>,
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

    /// 改标签的一个接一个做：同一个文件上两批同时读、改、写，后写完的会冲掉先写的。
    pub fn changes_tags(&self) -> bool {
        matches!(self, Self::ChangeTags { .. } | Self::ReplayTags { .. })
    }

    pub fn title(&self) -> String {
        self.title_in(bennu_localization::current_language())
    }

    pub fn title_in(&self, language: bennu_localization::UiLanguage) -> String {
        match self {
            Self::Rename { .. } => tr_in!(language, "Rename"),
            Self::BatchRename { .. } => tr_in!(language, "Batch Rename"),
            Self::CreateDirectory { .. } | Self::MakeMissingDirectories { .. } => {
                tr_in!(language, "New Folder")
            }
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
            Self::ChangeTags { .. } | Self::ReplayTags { .. } => tr_in!(language, "Change Tags"),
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
