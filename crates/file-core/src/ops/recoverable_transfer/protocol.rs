use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use super::super::copy::TransferConflictStrategy;
use super::super::metadata_loss::MetadataLossSummary;
use super::{ArtifactOwner, FileIdentity, OwnedArtifact, OwnedArtifactPlan, SourceManifest};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoverableTransferOperation {
    Copy,
    Move,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecoverableTransferRequest {
    #[serde(with = "super::path_codec")]
    pub source: PathBuf,
    #[serde(with = "super::path_codec")]
    pub requested_target: PathBuf,
    pub operation: RecoverableTransferOperation,
    pub conflict_strategy: TransferConflictStrategy,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct TransferWorkKey {
    pub transfer_index: u64,
    #[serde(with = "super::path_codec")]
    pub relative_path: PathBuf,
}

impl TransferWorkKey {
    pub fn top_level(transfer_index: u64) -> Self {
        Self {
            transfer_index,
            relative_path: PathBuf::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferExecutionKind {
    CopyToStage,
    MoveDirect,
    MoveToStage,
    MergeDirectory,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreparedTransfer {
    pub source_identity: FileIdentity,
    #[serde(with = "super::path_codec")]
    pub resolved_target: PathBuf,
    pub expected_target_identity: Option<FileIdentity>,
    pub execution: TransferExecutionKind,
    pub staging_plan: Option<OwnedArtifactPlan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StagedSourceLocation {
    OriginalPath,
    ArtifactPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StagingTransfer {
    pub prepared: PreparedTransfer,
    pub artifact: OwnedArtifact,
}

/// 枚举形态是旧检查点 JSON 的编码(`{"kind":"artifact","fields":{..}}`),保留
/// 它旧检查点才解码得出来。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", content = "fields", rename_all = "snake_case")]
pub enum CommitPayload {
    Artifact {
        artifact: OwnedArtifact,
        payload_identity: FileIdentity,
        source_location: StagedSourceLocation,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommitTransfer {
    pub prepared: PreparedTransfer,
    pub payload: CommitPayload,
    #[serde(default)]
    pub backup_identity: Option<FileIdentity>,
    /// 暂存时发现、已换算到最终位置的元数据问题,沿检查点一路带到 Completed,
    /// 崩溃恢复后完成时照样能提示。旧版本写入的检查点没有该字段——旧版本把
    /// 这类失败吞掉了,"没有记录"是唯一能得到的事实,所以缺省为空。
    #[serde(default, skip_serializing_if = "MetadataLossSummary::is_empty")]
    pub metadata_loss: MetadataLossSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RenamedDirectMove {
    pub prepared: PreparedTransfer,
    pub target_identity: FileIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BackupCreationTransfer {
    pub prepared: PreparedTransfer,
    pub payload: CommitPayload,
    /// 见 `CommitTransfer::metadata_loss`。
    #[serde(default, skip_serializing_if = "MetadataLossSummary::is_empty")]
    pub metadata_loss: MetadataLossSummary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceDisposition {
    Preserved,
    MovedByCommit,
    RequiresRetirement,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommittedTransfer {
    #[serde(with = "super::path_codec")]
    pub final_target: PathBuf,
    pub target_identity: FileIdentity,
    pub artifact: Option<OwnedArtifact>,
    pub source_disposition: SourceDisposition,
    #[serde(default)]
    pub backup_identity: Option<FileIdentity>,
    /// 见 `CommitTransfer::metadata_loss`。
    #[serde(default, skip_serializing_if = "MetadataLossSummary::is_empty")]
    pub metadata_loss: MetadataLossSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SourceRetirementPlan {
    pub committed: CommittedTransfer,
    pub artifact_plan: OwnedArtifactPlan,
    #[serde(default)]
    pub artifact: Option<OwnedArtifact>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RetiredSource {
    pub committed: CommittedTransfer,
    pub artifact: OwnedArtifact,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "outcome", content = "fields", rename_all = "snake_case")]
pub enum MergeChildOutcome {
    /// 装箱:完成记录携带元数据摘要后远大于 `Skipped`;serde 对 `Box<T>` 的
    /// 编码与 `T` 相同,已持久化的 JSON 不受影响。
    Committed(Box<CompletedTarget>),
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MergeChildCompletion {
    pub parent_key: TransferWorkKey,
    pub child_key: TransferWorkKey,
    pub outcome: MergeChildOutcome,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MergeTransfer {
    pub target_root_identity: FileIdentity,
    pub next_child: usize,
    pub active_child: Option<Box<TransferJournalRecord>>,
    #[serde(skip)]
    pub child_names: Vec<PathBuf>,
    #[serde(skip)]
    pub completed_children: Vec<MergeChildCompletion>,
    #[serde(skip)]
    pub completed_prefix_verified: bool,
}

impl PartialEq for MergeTransfer {
    fn eq(&self, other: &Self) -> bool {
        self.target_root_identity == other.target_root_identity
            && self.next_child == other.next_child
            && self.active_child == other.active_child
    }
}

impl Eq for MergeTransfer {}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompletedTarget {
    #[serde(with = "super::path_codec")]
    pub path: PathBuf,
    pub identity: FileIdentity,
    /// 见 `CommitTransfer::metadata_loss`;Merge 的根完成记录汇总全部子项。
    #[serde(default, skip_serializing_if = "MetadataLossSummary::is_empty")]
    pub metadata_loss: MetadataLossSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TransferFailureIntent {
    pub previous: Box<TransferCheckpoint>,
    pub diagnostic: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "state", content = "fields", rename_all = "snake_case")]
pub enum TransferCheckpoint {
    AwaitingManifest,
    Merging(MergeTransfer),
    StageCreationIntent(PreparedTransfer),
    Staging(StagingTransfer),
    DirectMoveIntent(PreparedTransfer),
    DirectMoveRenamed(RenamedDirectMove),
    BackupCreationIntent(BackupCreationTransfer),
    CommitIntent(CommitTransfer),
    TargetCommitted(CommittedTransfer),
    SourceRetirementIntent(Box<SourceRetirementPlan>),
    SourceRetired(Box<RetiredSource>),
    Completed(CompletedTarget),
    CancelIntent(Box<TransferCheckpoint>),
    Canceled {
        #[serde(with = "super::path_codec::optional")]
        final_target: Option<PathBuf>,
    },
    FailureIntent(TransferFailureIntent),
    Failed {
        #[serde(with = "super::path_codec::optional")]
        final_target: Option<PathBuf>,
        diagnostic: String,
    },
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TransferJournalRecord {
    pub task_id: u64,
    pub key: TransferWorkKey,
    pub request: RecoverableTransferRequest,
    pub checkpoint: TransferCheckpoint,
    pub revision: u64,
    #[serde(skip)]
    pub manifest: Option<SourceManifest>,
    #[serde(skip)]
    pub replacement_manifest: Option<SourceManifest>,
}

impl TransferJournalRecord {
    pub fn owner(&self, work_index: u64) -> ArtifactOwner {
        ArtifactOwner {
            task_id: self.task_id,
            transfer_index: self.key.transfer_index,
            work_index,
        }
    }
}

/// The one durable fact a step produces for its record. Steps never write the
/// journal themselves: the runner makes the step's filesystem effects durable
/// first, then commits the transitions of a whole batch in one transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferTransition {
    Checkpoint(TransferCheckpoint),
    ManifestAndCheckpoint {
        manifest: SourceManifest,
        replacement_manifest: Option<SourceManifest>,
        checkpoint: TransferCheckpoint,
    },
    MergeCompletionAndCheckpoint {
        completion: MergeChildCompletion,
        checkpoint: TransferCheckpoint,
    },
}

impl TransferTransition {
    pub fn checkpoint(&self) -> &TransferCheckpoint {
        match self {
            Self::Checkpoint(checkpoint)
            | Self::ManifestAndCheckpoint { checkpoint, .. }
            | Self::MergeCompletionAndCheckpoint { checkpoint, .. } => checkpoint,
        }
    }
}

/// One record's transition, guarded by the revision it was computed from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferJournalMutation {
    pub task_id: u64,
    pub key: TransferWorkKey,
    pub expected_revision: u64,
    pub transition: TransferTransition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferJournalError {
    StaleRevision,
    UserCancelled,
    ApplicationStopping,
    Storage(String),
}

pub type TransferJournalFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<u64>, TransferJournalError>> + Send + 'a>>;

pub trait TransferJournal: Send + Sync {
    /// Applies every mutation in one transaction, or none of them, and returns
    /// each record's new revision in order.
    fn commit(&self, mutations: Vec<TransferJournalMutation>) -> TransferJournalFuture<'_>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoverableTransferOutcome {
    pub source: PathBuf,
    pub final_target: Option<PathBuf>,
    pub metadata_loss: MetadataLossSummary,
}
