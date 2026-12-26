use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use tokio::fs;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::FileError;

use super::copy_verification::verify_copied_symbolic_link;
use super::metadata_loss::{MetadataKind, MetadataLossSummary};
use super::transfer_metadata::apply_transfer_metadata;
use super::transfer_object::{inspect_transfer_source, TransferSourceKind, TransferSourceObject};

mod moving;
mod nesting;
mod placement;
mod source_removal;
mod swapping;
use moving::move_item;
use nesting::ensure_directory_is_not_placed_inside_itself;
use placement::{place, resolve_destination, Placement};
use source_removal::SourceAfterPlacement;
pub use source_removal::{MovedSources, WrittenFilesystems};

/// 一次复制的结果:`target` 为 `None` 表示冲突策略跳过了本次复制;
/// `metadata_loss` 是内容已复制成功、但没能保留下来的元数据。
#[derive(Debug)]
pub struct CopiedTarget {
    pub target: Option<PathBuf>,
    pub metadata_loss: MetadataLossSummary,
    /// 替换已经成了，只是换下来的旧文件夹没删干净，还占着盘。
    pub leftover_backup: Option<FileError>,
}

impl CopiedTarget {
    fn skipped() -> Self {
        Self {
            target: None,
            metadata_loss: MetadataLossSummary::default(),
            leftover_backup: None,
        }
    }
}

/// 没放成。目标那边可能已经出现了一部分：看得见的都留着，不替用户删，报给调用方好让撤销收得走。
#[derive(Debug)]
pub struct StoppedTransfer {
    pub error: FileError,
    /// 这次新建的、里面只放了一部分的文件夹；替换时旁边隐藏的那一整份自己删掉，删不掉才报。
    pub unfinished: Option<PathBuf>,
}

impl From<FileError> for StoppedTransfer {
    fn from(error: FileError) -> Self {
        Self {
            error,
            unfinished: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyProgress {
    pub from: PathBuf,
    pub to: PathBuf,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

pub type ProgressSender = mpsc::UnboundedSender<CopyProgress>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferConflictStrategy {
    Fail,
    Replace,
    Skip,
    KeepBoth,
    Merge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperationRunState {
    Running,
    Paused,
    ApplicationStopping,
}

#[derive(Clone)]
pub struct FileOperationControls {
    cancel: CancellationToken,
    run_state: watch::Receiver<FileOperationRunState>,
}

impl FileOperationControls {
    pub fn new(
        cancel: CancellationToken,
        run_state: watch::Receiver<FileOperationRunState>,
    ) -> Self {
        Self { cancel, run_state }
    }

    pub fn running(cancel: CancellationToken) -> Self {
        let (_run_state_sender, run_state) = watch::channel(FileOperationRunState::Running);
        Self { cancel, run_state }
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// 已被取消或关机打断时的错误；还能继续（运行中，或只是暂停）时为 None。
    /// 读数据的地方被打断后，外层库常把错误包成自己的类型，原错误拿不回来，
    /// 只能事后按运行状态重新判定。
    pub fn interruption(&self) -> Option<FileError> {
        self.checkpoint_now()
            .err()
            .or_else(|| self.cancel.is_cancelled().then_some(FileError::Cancelled))
    }

    pub fn checkpoint_now(&self) -> Result<(), FileError> {
        match *self.run_state.borrow() {
            FileOperationRunState::ApplicationStopping => Err(FileError::ApplicationStopping),
            FileOperationRunState::Running if self.cancel.is_cancelled() => {
                Err(FileError::Cancelled)
            }
            FileOperationRunState::Running | FileOperationRunState::Paused => Ok(()),
        }
    }

    /// 等到被取消或程序要退出。给停不下来的一步用：不等它了，让它自己在后台做完。
    async fn interrupted(&mut self) -> FileError {
        loop {
            if let Some(interruption) = self.interruption() {
                return interruption;
            }
            tokio::select! {
                changed = self.run_state.changed() => {
                    if changed.is_err() {
                        self.cancel.cancelled().await;
                    }
                }
                _ = self.cancel.cancelled() => {}
            }
        }
    }

    /// 等下一次运行状态变化。外部子进程不经过本进程的检查点，监督方据此
    /// 冻结或恢复它。没人再能改状态（发送端已关闭）时返回 None。
    pub async fn run_state_changed(&mut self) -> Option<FileOperationRunState> {
        self.run_state.changed().await.ok()?;
        Some(*self.run_state.borrow_and_update())
    }

    /// 任务要用户拿主意（目标盘放不下）时：`ask` 把问题发给界面，之后队列对运行状态的任何改动
    /// 都算回答——界面停下任务、用户点重试再恢复，两次改动可能被合成一次；任务原本就停着时
    /// 界面不再停，只等恢复。最后等它在运行；取消、退出照常返回错误。
    /// 先记下当前状态再发问题，回答来得再快也不会漏看。
    pub async fn ask_and_wait_for_resume(
        &mut self,
        ask: impl std::future::Future<Output = ()>,
    ) -> Result<(), FileError> {
        self.run_state.borrow_and_update();
        ask.await;
        tokio::select! {
            changed = self.run_state.changed() => {
                if changed.is_err() {
                    return Err(FileError::ApplicationStopping);
                }
            }
            _ = self.cancel.cancelled() => {}
        }
        self.wait_until_running().await
    }

    pub async fn wait_until_running(&mut self) -> Result<(), FileError> {
        loop {
            match *self.run_state.borrow() {
                FileOperationRunState::ApplicationStopping => {
                    return Err(FileError::ApplicationStopping)
                }
                FileOperationRunState::Running if self.cancel.is_cancelled() => {
                    return Err(FileError::Cancelled)
                }
                FileOperationRunState::Running => return Ok(()),
                FileOperationRunState::Paused => {}
            }

            tokio::select! {
                changed = self.run_state.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                }
                _ = self.cancel.cancelled() => {
                    if *self.run_state.borrow() == FileOperationRunState::ApplicationStopping {
                        return Err(FileError::ApplicationStopping);
                    }
                    return Err(FileError::Cancelled);
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct FileTransferOptions {
    pub(super) controls: FileOperationControls,
    pub(super) progress: Option<ProgressSender>,
    pub(super) conflict_strategy: TransferConflictStrategy,
    /// 按设备对缓存的搬运策略引擎(克隆/内核快拷/用户态阶梯)。
    pub(super) strategy_engine:
        Option<std::sync::Arc<crate::ops::transfer_strategy::TransferStrategyEngine>>,
}

impl FileTransferOptions {
    pub fn new(controls: FileOperationControls) -> Self {
        Self {
            controls,
            progress: None,
            conflict_strategy: TransferConflictStrategy::Fail,
            strategy_engine: None,
        }
    }

    pub fn running(cancel: CancellationToken) -> Self {
        Self::new(FileOperationControls::running(cancel))
    }

    pub fn with_progress_sender(mut self, progress: ProgressSender) -> Self {
        self.progress = Some(progress);
        self
    }

    pub fn with_optional_progress(mut self, progress: Option<ProgressSender>) -> Self {
        self.progress = progress;
        self
    }

    pub fn with_conflict_strategy(mut self, conflict_strategy: TransferConflictStrategy) -> Self {
        self.conflict_strategy = conflict_strategy;
        self
    }

    /// 附加搬运策略引擎;同一任务的全部记录共享设备能力缓存。
    pub fn with_strategy_engine(
        mut self,
        strategy_engine: std::sync::Arc<crate::ops::transfer_strategy::TransferStrategyEngine>,
    ) -> Self {
        self.strategy_engine = Some(strategy_engine);
        self
    }
}

pub async fn copy_path(
    from: impl AsRef<Path>,
    to: impl AsRef<Path>,
    cancel: CancellationToken,
    progress: Option<ProgressSender>,
) -> Result<MetadataLossSummary, FileError> {
    copy_path_with_options(
        from,
        to,
        FileTransferOptions::running(cancel).with_optional_progress(progress),
    )
    .await
    .map(|copied| copied.metadata_loss)
    .map_err(|stopped| stopped.error)
}

pub async fn copy_path_with_options(
    from: impl AsRef<Path>,
    to: impl AsRef<Path>,
    transfer_options: FileTransferOptions,
) -> Result<CopiedTarget, StoppedTransfer> {
    let from = from.as_ref().to_path_buf();
    let to = to.as_ref().to_path_buf();
    let mut controls = transfer_options.controls.clone();
    controls.wait_until_running().await?;
    let source_object = inspect_transfer_source(&from).await?;

    copy_path_with_inspected_source(&from, &to, &source_object, transfer_options).await
}

async fn copy_path_with_inspected_source(
    from: &Path,
    to: &Path,
    source_object: &TransferSourceObject,
    transfer_options: FileTransferOptions,
) -> Result<CopiedTarget, StoppedTransfer> {
    let FileTransferOptions {
        mut controls,
        progress,
        conflict_strategy,
        strategy_engine,
    } = transfer_options;
    controls.wait_until_running().await?;
    ensure_directory_is_not_placed_inside_itself(from, to, &source_object.metadata).await?;
    let Some(destination) =
        resolve_destination(from, to, &source_object.metadata, conflict_strategy).await?
    else {
        return Ok(CopiedTarget::skipped());
    };
    place(
        from,
        destination,
        source_object,
        conflict_strategy,
        &mut Placement {
            controls: &mut controls,
            progress: progress.as_ref(),
            strategy_engine: strategy_engine.as_deref(),
            source_after: SourceAfterPlacement::Keep,
        },
    )
    .await
}

/// 移动一项。同一个文件系统上是不覆盖的改名；跨文件系统时按复制的规则放到目标，放好的源记进 `moved`，
/// 调用方等目标真写到盘上之后再删（出错、取消时也记着已经放好的那些）。冲突策略与复制相同。
pub async fn move_path_with_options(
    from: impl AsRef<Path>,
    to: impl AsRef<Path>,
    transfer_options: FileTransferOptions,
    moved: &MovedSources,
) -> Result<CopiedTarget, StoppedTransfer> {
    let (from, to) = (from.as_ref(), to.as_ref());
    let FileTransferOptions {
        mut controls,
        progress,
        conflict_strategy,
        strategy_engine,
    } = transfer_options;
    controls.wait_until_running().await?;
    let source_object = inspect_transfer_source(from).await?;
    ensure_directory_is_not_placed_inside_itself(from, to, &source_object.metadata).await?;
    let Some(destination) =
        resolve_destination(from, to, &source_object.metadata, conflict_strategy).await?
    else {
        return Ok(CopiedTarget::skipped());
    };
    move_item(
        from,
        &source_object,
        destination,
        conflict_strategy,
        moved,
        &mut Placement {
            controls: &mut controls,
            progress: progress.as_ref(),
            strategy_engine: strategy_engine.as_deref(),
            source_after: SourceAfterPlacement::Keep,
        },
    )
    .await
}

/// 符号链接复制的唯一规则：建链接、校验链接目标、尽力恢复元数据，返回没能保留的种类。
/// 串行复制和可恢复传输的并行暂存都走这里，保真结果不因路径不同而不同。中间不看取消：链接一建就在正式名上了，
/// 停在这里就是留下一个没人认的。
#[cfg(unix)]
pub(super) async fn copy_symbolic_link_to_target(
    from: &Path,
    to: &Path,
    source_object: &TransferSourceObject,
) -> Result<BTreeSet<MetadataKind>, FileError> {
    let TransferSourceKind::SymbolicLink {
        target: link_target,
    } = &source_object.kind
    else {
        unreachable!();
    };
    fs::symlink(link_target, to)
        .await
        .map_err(|source| FileError::Copy {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            source,
        })?;

    // 建好的链接出了问题也留着：失败时不删用户看得见的东西。
    verify_copied_symbolic_link(from, to, link_target).await?;
    apply_transfer_metadata(from, to, source_object).await
}

#[cfg(not(unix))]
pub(super) async fn copy_symbolic_link_to_target(
    from: &Path,
    _to: &Path,
    _source_object: &TransferSourceObject,
    _controls: &mut FileOperationControls,
) -> Result<BTreeSet<MetadataKind>, FileError> {
    Err(FileError::InvalidInput {
        path: from.to_path_buf(),
        message: "cannot transfer symbolic links on this platform".to_owned(),
    })
}

#[cfg(test)]
mod controls_tests {
    use std::time::Duration;

    use super::*;

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    #[tokio::test]
    async fn the_answer_is_a_pause_and_then_a_resume() {
        let (run_state, receiver) = watch::channel(FileOperationRunState::Running);
        let mut controls = FileOperationControls::new(CancellationToken::new(), receiver);
        let wait = tokio::spawn(async move { controls.ask_and_wait_for_resume(async {}).await });

        settle().await;
        assert!(!wait.is_finished(), "asked, no answer yet");
        run_state.send(FileOperationRunState::Paused).unwrap();
        settle().await;
        assert!(!wait.is_finished(), "paused: the user is deciding");
        run_state.send(FileOperationRunState::Running).unwrap();

        assert!(wait.await.unwrap().is_ok());
    }

    /// 界面停下又马上恢复，两次改动合成一次也算回答。
    #[tokio::test]
    async fn an_answer_that_arrives_at_once_is_not_missed() {
        let (run_state, receiver) = watch::channel(FileOperationRunState::Running);
        let mut controls = FileOperationControls::new(CancellationToken::new(), receiver);

        let answer = async {
            run_state.send(FileOperationRunState::Paused).unwrap();
            run_state.send(FileOperationRunState::Running).unwrap();
        };
        let waited = tokio::time::timeout(
            Duration::from_secs(5),
            controls.ask_and_wait_for_resume(answer),
        )
        .await;

        assert!(matches!(waited, Ok(Ok(()))));
    }

    #[tokio::test]
    async fn cancelling_while_waiting_for_an_answer_stops_the_wait() {
        let (_run_state, receiver) = watch::channel(FileOperationRunState::Paused);
        let cancel = CancellationToken::new();
        let mut controls = FileOperationControls::new(cancel.clone(), receiver);
        let wait = tokio::spawn(async move { controls.ask_and_wait_for_resume(async {}).await });

        settle().await;
        cancel.cancel();

        assert!(matches!(wait.await.unwrap(), Err(FileError::Cancelled)));
    }
}
