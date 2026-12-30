//! 文件操作执行后的结果：成功/失败/取消各自带着"已经生效的那一部分"，
//! 界面据此记撤销历史、迁移浏览路径、给完成提示。

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bennu_localization::{tr_in, UiLanguage};
use file_core::{
    CompletedBatchRename, FileError, FileTagChange, InvalidEntryName, MetadataKind,
    MetadataLossSummary, TrashRestoreEntry,
};

use crate::events::ITEMS_PER_EVENT;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CompletedTransfer {
    pub source: PathBuf,
    pub target: PathBuf,
}

/// 撤销收纳后保留下来的新建目录与删不掉的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptNewFolder {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperationHistoryEligibility {
    Replayable,
    NotReplayable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedPathMigration {
    source: PathBuf,
    destination: PathBuf,
}

impl CompletedPathMigration {
    pub fn new(source: PathBuf, destination: PathBuf) -> Self {
        Self {
            source,
            destination,
        }
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    /// 只在原来的目录里改了名，上级目录没变。
    pub fn renames_in_place(&self) -> bool {
        self.source.parent() == self.destination.parent()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOperationOutcome {
    NoHistory,
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    BatchRename {
        renames: Vec<CompletedBatchRename>,
    },
    CreateDirectory {
        path: PathBuf,
    },
    /// 高级新建文件夹成果：请求的叶子路径（重做按它重建）、各叶子实际建成的目录
    /// （重名时续编号）、本次新建的全部目录（按创建顺序）、整批移入第一个叶子的条目。
    CreateDirectories {
        parent: PathBuf,
        leaves: Vec<String>,
        leaf_paths: Vec<PathBuf>,
        created: Vec<PathBuf>,
        moved: Vec<CompletedTransfer>,
    },
    /// 要做的时候没有的那几级，从外到里；同时要它的几个任务各自都报。
    MadeMissingDirectories {
        directories: Vec<PathBuf>,
    },
    CreateEmptyFile {
        path: PathBuf,
    },
    /// `untrashable` 是所在位置用不了回收站、原样没动的请求路径，结束后问用户要不要
    /// 永久删除。
    Trash {
        entries: Vec<TrashRestoreEntry>,
        untrashable: Vec<PathBuf>,
    },
    Restore {
        entries: Vec<TrashRestoreEntry>,
        restored_paths: Vec<PathBuf>,
    },
    /// 不可重放的复制(例如目标冲突按 Replace/Merge 处理)也走这里而不是
    /// `NoHistory`,否则完成提示所需的 `metadata_loss` 会随之丢失。
    ///
    /// `left_behind` 是没算做成、目标那边却多出来的（源都还在，原来也没有）：放了一半的文件夹，移动时还没删源的
    /// 整份。撤销把它们收进回收站，别的部分撤不撤得了都一样。
    Copy {
        transfers: Vec<CompletedTransfer>,
        left_behind: Vec<PathBuf>,
        history_eligibility: FileOperationHistoryEligibility,
        metadata_loss: MetadataLossSummary,
    },
    Move {
        transfers: Vec<CompletedTransfer>,
        left_behind: Vec<PathBuf>,
        history_eligibility: FileOperationHistoryEligibility,
        metadata_loss: MetadataLossSummary,
    },
    /// 用选中项新建文件夹的成果:新目录连同整批移入的条目一起撤销/重做。
    /// 以管理员身份新建出来的（续编号后的实际路径）：之后进改名态；不进撤销历史。
    AdministratorCreated {
        path: PathBuf,
    },
    /// 以管理员身份改的名：打开着的路径跟着走；不进撤销历史。
    AdministratorRenamed {
        from: PathBuf,
        to: PathBuf,
    },
    GatheredIntoNewFolder {
        directory: PathBuf,
        moved: Vec<CompletedTransfer>,
    },
    /// 撤销收纳：条目都已移回；新建目录里有了别的内容时保留并提示，不算失败。
    NewFolderUngathered {
        kept_directories: Vec<KeptNewFolder>,
    },
    /// 真改了的那些文件；本来就是那样的不在里面。
    TagsChanged {
        changes: Vec<FileTagChange>,
    },
    Convert {
        /// 逐文件失败的「源名: 原因」清单;空表示全部成功。
        failures: Vec<String>,
        /// 转换出来的文件，按请求的顺序。撤销转换就是把它们移到回收站。
        outputs: Vec<PathBuf>,
    },
    /// 新建的压缩包。撤销就是把它移到回收站。
    CreatedArchive {
        archive: PathBuf,
    },
    /// 解压放出来的那一项（压缩包旁边的顶层文件夹，或者新建的包名文件夹）。
    Extracted {
        placed: PathBuf,
    },
}

/// 停下的任务带着 `partial_outcome`：停下前已经生效的那部分（什么都没做时为
/// `NoHistory`），浏览路径按它迁移，普通任务按它记撤销历史。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOperationCompletion {
    Succeeded(FileOperationOutcome),
    Failed {
        error: String,
        partial_outcome: FileOperationOutcome,
    },
    Canceled(FileOperationOutcome),
    /// 重命名在改动任何东西之前被拒。与 `Failed` 分开：用户发起的重命名据此
    /// 重新打开输入框让用户换名字，而不只是弹一条错误。
    RenameRejected {
        path: PathBuf,
        attempted_name: OsString,
        reason: RenameRejection,
    },
}

/// 重命名被拒的原因。输入时按已加载条目的预检与执行端的原子判定给出同一种原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameRejection {
    NameTaken,
    InvalidName(InvalidEntryName),
}

impl RenameRejection {
    pub fn from_error(error: &FileError) -> Option<Self> {
        match error {
            FileError::EntryNameTaken { .. } => Some(Self::NameTaken),
            FileError::InvalidEntryName { reason, .. } => Some(Self::InvalidName(*reason)),
            _ => None,
        }
    }

    pub fn message(self, language: UiLanguage) -> String {
        match self {
            Self::NameTaken => tr_in!(language, "A file or folder with this name already exists."),
            Self::InvalidName(InvalidEntryName::Empty) => tr_in!(language, "Enter a name."),
            Self::InvalidName(
                InvalidEntryName::CurrentDirectory | InvalidEntryName::ParentDirectory,
            ) => tr_in!(language, "\".\" and \"..\" cannot be used as names."),
            Self::InvalidName(InvalidEntryName::ContainsSlash) => {
                tr_in!(language, "Names cannot contain \"/\".")
            }
            Self::InvalidName(InvalidEntryName::ContainsNul) => {
                tr_in!(language, "Names cannot contain NUL characters.")
            }
        }
    }
}

impl FileOperationCompletion {
    pub fn from_result(result: Result<FileOperationOutcome, String>) -> Self {
        match result {
            Ok(outcome) => Self::Succeeded(outcome),
            Err(error) => Self::Failed {
                error,
                partial_outcome: FileOperationOutcome::NoHistory,
            },
        }
    }

    /// 改了名、换了地方，做的时候还没说过的：移动的已经一批批说过（`FileOperationEvent::MovesRenamed`），不在这里。
    /// 照先后一批批跟着换路径，几万个挤在一批里要占住界面好几帧。
    pub fn unannounced_migrations(&self) -> Vec<CompletedPathMigrations> {
        match self {
            Self::Succeeded(FileOperationOutcome::Move { .. })
            | Self::Failed {
                partial_outcome: FileOperationOutcome::Move { .. },
                ..
            }
            | Self::Canceled(FileOperationOutcome::Move { .. })
            | Self::RenameRejected { .. } => Vec::new(),
            Self::Succeeded(outcome)
            | Self::Failed {
                partial_outcome: outcome,
                ..
            }
            | Self::Canceled(outcome) => in_batches(outcome.completed_path_migrations()),
        }
    }
}

impl FileOperationOutcome {
    /// 一个都没放进回收站：什么都没做，界面改问要不要永久删除。
    pub fn nothing_could_be_trashed(&self) -> bool {
        matches!(self, Self::Trash { entries, untrashable }
            if entries.is_empty() && !untrashable.is_empty())
    }

    pub fn completion_warning(&self, language: UiLanguage) -> Option<String> {
        const MAX_CONVERT_FAILURE_DETAILS: usize = 5;

        if let Self::Copy { metadata_loss, .. } | Self::Move { metadata_loss, .. } = self {
            return metadata_loss_warning(metadata_loss, language);
        }

        if let Self::NewFolderUngathered { kept_directories } = self {
            if kept_directories.is_empty() {
                return None;
            }
            let kept = kept_directories
                .iter()
                .map(|folder| tr_in!(language, "%1 (%2)", folder.path.display(), folder.reason))
                .collect::<Vec<_>>();
            return Some(tr_in!(
                language,
                "Items were moved back, but these new folders could not be removed: %1",
                kept.join(&tr_in!(language, "; "))
            ));
        }

        if let Self::Trash { untrashable, .. } = self {
            let kept = match untrashable.as_slice() {
                [] => return None,
                [only] => shown_name(only),
                kept => tr_in!(language, "%1 items", kept.len()),
            };
            return Some(tr_in!(language, "%1 can't be moved to Trash here", kept));
        }

        let Self::Convert { failures, .. } = self else {
            return None;
        };
        if failures.is_empty() {
            return None;
        }
        let mut details = failures
            .iter()
            .take(MAX_CONVERT_FAILURE_DETAILS)
            .cloned()
            .collect::<Vec<_>>();
        let remaining = failures.len().saturating_sub(MAX_CONVERT_FAILURE_DETAILS);
        if remaining > 0 {
            details.push(tr_in!(language, "... (+%1)", remaining));
        }
        Some(tr_in!(
            language,
            "Some files could not be converted: %1",
            details.join(&tr_in!(language, "; "))
        ))
    }
}

fn shown_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// 内容已复制成功、但部分元数据没能保留时的完成提示;摘要里的样本数已由
/// file-core 按界面展示上限截断,其余条目只计数。
fn metadata_loss_warning(
    metadata_loss: &MetadataLossSummary,
    language: UiLanguage,
) -> Option<String> {
    if metadata_loss.is_empty() {
        return None;
    }
    let mut items = metadata_loss
        .samples
        .iter()
        .map(|sample| {
            let name = shown_name(&sample.path);
            let kinds = sample
                .kinds
                .iter()
                .map(|kind| match kind {
                    MetadataKind::Permissions => tr_in!(language, "permissions"),
                    MetadataKind::ExtendedAttributes => tr_in!(language, "extended attributes"),
                    MetadataKind::AccessControlList => tr_in!(language, "access control list"),
                })
                .collect::<Vec<_>>()
                .join(&tr_in!(language, ", "));
            tr_in!(language, "%1 (%2)", name, kinds)
        })
        .collect::<Vec<_>>();
    let remaining = metadata_loss
        .affected_entries
        .saturating_sub(items.len() as u64);
    if remaining > 0 {
        items.push(tr_in!(language, "... (+%1)", remaining));
    }
    Some(tr_in!(
        language,
        "Some file attributes could not be preserved: %1",
        items.join(&tr_in!(language, "; "))
    ))
}

/// 做完的任务留下的东西在哪：点任务行时去那里看。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Landing {
    /// 生成、放到、改成的这些条目（第一项所在的文件夹打开，同一文件夹里的都选中）。
    Entries(Arc<[PathBuf]>),
    /// 进了回收站。
    Trash,
    /// 没有能看的：永久删除了、清空了回收站、执行了命令。
    #[default]
    Nowhere,
}

impl FileOperationOutcome {
    pub fn landing(&self) -> Landing {
        let entries = match self {
            Self::NoHistory | Self::NewFolderUngathered { .. } => return Landing::Nowhere,
            Self::Trash { .. } => return Landing::Trash,
            Self::Rename { to, .. } | Self::AdministratorRenamed { to, .. } => vec![to.clone()],
            Self::BatchRename { renames } => {
                renames.iter().map(|rename| rename.to.clone()).collect()
            }
            Self::CreateDirectory { path }
            | Self::CreateEmptyFile { path }
            | Self::AdministratorCreated { path } => vec![path.clone()],
            Self::CreateDirectories { leaf_paths, .. } => leaf_paths.clone(),
            Self::Restore { restored_paths, .. } => restored_paths.clone(),
            Self::Copy { transfers, .. } | Self::Move { transfers, .. } => transfers
                .iter()
                .map(|transfer| transfer.target.clone())
                .collect(),
            Self::GatheredIntoNewFolder { directory, .. } => vec![directory.clone()],
            Self::MadeMissingDirectories { directories } => directories.clone(),
            Self::Convert { outputs, .. } => outputs.clone(),
            Self::CreatedArchive { archive } => vec![archive.clone()],
            Self::Extracted { placed } => vec![placed.clone()],
            Self::TagsChanged { changes } => {
                changes.iter().map(|change| change.path.clone()).collect()
            }
        };
        if entries.is_empty() {
            Landing::Nowhere
        } else {
            Landing::Entries(entries.into())
        }
    }
}

impl FileOperationOutcome {
    pub fn completed_path_migrations(&self) -> Vec<CompletedPathMigration> {
        match self {
            Self::Rename { from, to } | Self::AdministratorRenamed { from, to } => {
                vec![CompletedPathMigration::new(from.clone(), to.clone())]
            }
            Self::BatchRename { renames } => renames
                .iter()
                .map(|rename| CompletedPathMigration::new(rename.from.clone(), rename.to.clone()))
                .collect(),
            Self::Move { transfers, .. } => transfers
                .iter()
                .map(|transfer| {
                    CompletedPathMigration::new(transfer.source.clone(), transfer.target.clone())
                })
                .collect(),
            Self::NoHistory
            | Self::CreateDirectory { .. }
            | Self::AdministratorCreated { .. }
            | Self::CreateDirectories { .. }
            | Self::MadeMissingDirectories { .. }
            | Self::CreateEmptyFile { .. }
            | Self::Trash { .. }
            | Self::Restore { .. }
            | Self::Copy { .. }
            | Self::GatheredIntoNewFolder { .. }
            | Self::NewFolderUngathered { .. }
            | Self::Convert { .. }
            | Self::CreatedArchive { .. }
            | Self::Extracted { .. }
            | Self::TagsChanged { .. } => Vec::new(),
        }
    }
}

/// 分成一批批的，每批 [`ITEMS_PER_EVENT`] 条上下。改成的名字后面还有一条要拿走它的（互换、绕成一圈的）放在同一批：
/// 分开的话，刚换到这个名字的路径会被后一批又带走。
fn in_batches(migrations: Vec<CompletedPathMigration>) -> Vec<CompletedPathMigrations> {
    let leaves_at: HashMap<PathBuf, usize> = migrations
        .iter()
        .enumerate()
        .map(|(position, migration)| (migration.source.clone(), position))
        .collect();
    let mut batches = Vec::new();
    let mut batch = Vec::new();
    let mut together_until = 0;
    for (position, migration) in migrations.into_iter().enumerate() {
        if let Some(taken_away_at) = leaves_at.get(&migration.destination) {
            together_until = together_until.max(*taken_away_at);
        }
        batch.push(migration);
        if batch.len() >= ITEMS_PER_EVENT && position >= together_until {
            batches.push(std::mem::take(&mut batch).into());
        }
    }
    if !batch.is_empty() {
        batches.push(batch.into());
    }
    batches
}

/// 一批完成的路径迁移，按源路径建了索引：问一个路径迁到了哪、变没变，只沿它的上级逐级查，和这批
/// 有多少条无关。一次移动、改名上万个文件时，界面要对每个条目、每个选中项问一遍，逐条比是平方级。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompletedPathMigrations {
    migrations: Vec<CompletedPathMigration>,
    by_source: HashMap<PathBuf, usize>,
    /// 源路径的上级目录 → 这些迁移：一个目录的列表里哪些条目被搬走了，不用把整批过一遍。
    by_source_parent: HashMap<PathBuf, Vec<usize>>,
}

impl From<Vec<CompletedPathMigration>> for CompletedPathMigrations {
    fn from(migrations: Vec<CompletedPathMigration>) -> Self {
        let by_source = migrations
            .iter()
            .enumerate()
            .map(|(index, migration)| (migration.source.clone(), index))
            .collect();
        let mut by_source_parent: HashMap<PathBuf, Vec<usize>> = HashMap::new();
        for (index, migration) in migrations.iter().enumerate() {
            if let Some(parent) = migration.source.parent() {
                by_source_parent
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(index);
            }
        }
        Self {
            migrations,
            by_source,
            by_source_parent,
        }
    }
}

impl std::ops::Deref for CompletedPathMigrations {
    type Target = [CompletedPathMigration];

    fn deref(&self) -> &Self::Target {
        &self.migrations
    }
}

impl CompletedPathMigrations {
    /// 源路径直接在 `directory` 里的迁移。
    pub fn sources_in<'a>(
        &'a self,
        directory: &Path,
    ) -> impl Iterator<Item = &'a CompletedPathMigration> + 'a {
        self.by_source_parent
            .get(directory)
            .into_iter()
            .flatten()
            .map(|index| &self.migrations[*index])
    }

    /// 搬走的正是 `path` 自己（不是它的上级）的那条迁移。
    pub fn migration_of(&self, path: &Path) -> Option<&CompletedPathMigration> {
        self.by_source.get(path).map(|index| &self.migrations[*index])
    }

    /// 管着 `path` 的那条迁移：源是它自己或它最近的一级上级（嵌套搬动时里层的说了算）。
    fn governing(&self, path: &Path) -> Option<&CompletedPathMigration> {
        path.ancestors()
            .find_map(|ancestor| self.by_source.get(ancestor))
            .map(|index| &self.migrations[*index])
    }
}

pub fn path_after_completed_migrations(
    original_path: &Path,
    migrations: &CompletedPathMigrations,
) -> PathBuf {
    match migrations.governing(original_path) {
        Some(migration) => match original_path.strip_prefix(&migration.source) {
            Ok(suffix) if suffix.as_os_str().is_empty() => migration.destination.clone(),
            Ok(suffix) => migration.destination.join(suffix),
            Err(_) => original_path.to_path_buf(),
        },
        None => original_path.to_path_buf(),
    }
}

/// 这批改动会不会改掉 `path`：它自己或它的某一级上级正是被搬走的源。
pub fn completed_migrations_change_path(path: &Path, migrations: &CompletedPathMigrations) -> bool {
    migrations.governing(path).is_some()
}

pub fn completed_migrations_touch_directory_tree(
    directory: &Path,
    migrations: &CompletedPathMigrations,
) -> bool {
    migrations.iter().any(|migration| {
        migration.source.strip_prefix(directory).is_ok()
            || migration.destination.strip_prefix(directory).is_ok()
    })
}

/// 从 `directory` 这棵树里移到树外的源路径。`directory` 自己被移走时它也在里面，
/// 那是整棵树换了地方，调用方要另算。
pub fn completed_migrations_leaving_directory_tree<'a>(
    directory: &'a Path,
    migrations: &'a CompletedPathMigrations,
) -> impl Iterator<Item = &'a Path> {
    migrations
        .iter()
        .filter(move |migration| {
            migration.source.starts_with(directory) && !migration.destination.starts_with(directory)
        })
        .map(|migration| migration.source.as_path())
}

pub fn completed_migrations_move_within_directory_tree(
    directory: &Path,
    migrations: &CompletedPathMigrations,
) -> bool {
    migrations.iter().any(|migration| {
        migration.source.starts_with(directory) && migration.destination.starts_with(directory)
    })
}

#[cfg(test)]
#[path = "outcome_tests.rs"]
mod tests;
