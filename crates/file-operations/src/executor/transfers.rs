//! 复制、复制副本、移动：先给「保留两者」的项定名、数一遍（进度总数、空间检查），
//! 再按目标盘的并行度同时做顶层各项。
//! 不写状态库；中途崩溃就停在那，已经放好的留着，没写完的文件是它的 `.part`。
//! 一项出错不拦其它项：能做的都做完，最后按第一个错误收尾，已完成的照常进入部分结果。
//! 跨盘移动的源最后一起删：全部放好、目标盘真写完之后（见 [`UnfinishedMoves`]）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use file_core::{
    claim_keep_both_targets, copy_path_with_options, move_path_with_options, CopiedTarget,
    FileError, FileOperationControls, FileTransferOptions, MovedSources, SpaceShortage,
    StoppedTransfer, TransferConflictStrategy, TransferOperation, TransferRequest,
    TransferStrategyEngine, TransferSurvey, WrittenFilesystems,
};

use crate::events::{space_shortage_reason, ITEMS_PER_EVENT};
use crate::{
    file_error_text, CompletedTransfer, FileOperationCompletion, FileOperationEvent,
    FileOperationEventSender, FileOperationHistoryEligibility, FileOperationOutcome,
    QueuedTransfer, TransferEntrySnapshot,
};

use super::{progress_due, QueuedTransferMode, BYTE_PROGRESS_UI_INTERVAL};

mod progress;
use progress::TransferProgress;

pub(super) async fn run_queued_transfers(
    mut transfers: Vec<QueuedTransfer>,
    controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
    mode: QueuedTransferMode,
) -> FileOperationCompletion {
    let mut settled = SettledTransfers {
        history_eligibility: if transfers.iter().all(history_safe_transfer) {
            FileOperationHistoryEligibility::Replayable
        } else {
            FileOperationHistoryEligibility::NotReplayable
        },
        mode,
        transfers: Vec::new(),
        left_behind: Vec::new(),
        metadata_loss: file_core::MetadataLossSummary::default(),
    };
    let mut requests = transfers
        .iter()
        .map(|transfer| TransferRequest {
            source: transfer.source.clone(),
            target: transfer.target.clone(),
            operation: mode.operation(),
            conflict_strategy: transfer.conflict_strategy,
        })
        .collect::<Vec<_>>();
    // 各项同时放，「保留两者」的名字先按顺序定好：占位行从一开始就是最后的名字。
    let targets = match claim_keep_both_targets(&requests).await {
        Ok(targets) => targets,
        Err(error) => return settled.stopped(error),
    };
    for ((transfer, request), target) in transfers.iter_mut().zip(&mut requests).zip(targets) {
        request.target.clone_from(&target);
        transfer.target = target;
    }
    let mut progress = TransferProgress::new(&transfers, mode);
    send_incoming(output, task_id, progress.take_changes()).await;
    let survey = match survey_transfers(&requests, &controls, task_id, output).await {
        Ok(survey) => survey,
        Err(error) => return settled.stopped(error),
    };
    if let Err(error) = wait_until_space_fits(&survey, &controls, task_id, output).await {
        return match error {
            FileError::NotEnoughSpace(shortage) => FileOperationCompletion::Failed {
                error: space_shortage_reason(&shortage),
                partial_outcome: settled.outcome(),
            },
            error => settled.stopped(error),
        };
    }
    progress.count(&survey);

    let mut runner = TransferRunner {
        progress,
        last_sent_at: None,
        renamed: Vec::new(),
        task_id,
        output,
    };
    let engines = strategy_engines(&transfers).await;
    let parallelism = || {
        let each = engines.values().map(|engine| engine.parallelism());
        each.max().unwrap_or(1)
    };
    let (progress_sender, mut progress_events) = tokio::sync::mpsc::unbounded_channel();
    let mut running = tokio::task::JoinSet::new();
    let mut pending = transfers.iter().cloned().enumerate();
    let mut first_error: Option<FileError> = None;
    let mut stopped: Option<FileError> = None;
    let mut unfinished = UnfinishedMoves::default();
    loop {
        while stopped.is_none() && running.len() < parallelism() {
            let Some((index, transfer)) = pending.next() else {
                break;
            };
            runner.progress.start(index);
            let options = FileTransferOptions::new(controls.clone())
                .with_progress_sender(progress_sender.clone())
                .with_conflict_strategy(transfer.conflict_strategy);
            let options = match engines.get(target_parent(&transfer.target)) {
                Some(engine) => options.with_strategy_engine(engine.clone()),
                None => options,
            };
            let moved = MovedSources::new(unfinished.written.clone());
            running.spawn(async move {
                let placed = match mode {
                    QueuedTransferMode::Copy => {
                        copy_path_with_options(&transfer.source, &transfer.target, options).await
                    }
                    QueuedTransferMode::Move => {
                        move_path_with_options(&transfer.source, &transfer.target, options, &moved)
                            .await
                    }
                };
                (index, transfer.source, placed, moved)
            });
        }
        tokio::select! {
            Some(event) = progress_events.recv() => {
                runner.progress.observe(&event);
                runner.send_progress_if_due().await;
            }
            finished = running.join_next() => {
                let Some(finished) = finished else { break };
                let Ok((index, source, placed, moved)) = finished else { continue };
                // 这一项的进度事件都先算进去，再结算它。
                while let Ok(event) = progress_events.try_recv() {
                    runner.progress.observe(&event);
                }
                runner.progress.settle(index);
                let placed = match placed {
                    Ok(CopiedTarget { target, metadata_loss, leftover_backup }) => {
                        settled.metadata_loss.absorb(metadata_loss);
                        first_error = first_error.or(leftover_backup);
                        let transfer = target.map(|target| CompletedTransfer { source, target });
                        match transfer {
                            Some(transfer) if history_safe_transfer(&transfers[index]) => {
                                Placed::New(transfer)
                            }
                            Some(transfer) => Placed::OntoExisting(transfer),
                            None => Placed::Nothing,
                        }
                    }
                    Err(StoppedTransfer { error, unfinished }) => {
                        match error {
                            FileError::Cancelled | FileError::ApplicationStopping => {
                                stopped.get_or_insert(error);
                            }
                            error => {
                                first_error.get_or_insert(error);
                            }
                        }
                        unfinished.map_or(Placed::Nothing, Placed::Part)
                    }
                };
                match placed {
                    placed if !moved.is_empty() => {
                        unfinished.moves.push(UnfinishedMove { placed, moved });
                    }
                    Placed::New(transfer) | Placed::OntoExisting(transfer) => {
                        if mode == QueuedTransferMode::Move {
                            runner.renamed.push(transfer.clone());
                        }
                        settled.transfers.push(transfer);
                    }
                    Placed::Part(folder) => settled.left_behind.push(folder),
                    Placed::Nothing => {}
                }
                runner.send_progress_if_due().await;
            }
        }
    }
    runner.send_progress().await;
    if stopped.is_some() {
        settled.leave_behind(
            unfinished
                .moves
                .into_iter()
                .map(|unfinished| unfinished.placed),
        );
    } else if !unfinished.moves.is_empty() {
        let renamed_already = settled.transfers.len();
        let _ = output.send(FileOperationEvent::Flushing { task_id }).await;
        match unfinished.finish(controls, &mut settled).await {
            Ok(()) => {}
            Err(error @ (FileError::Cancelled | FileError::ApplicationStopping)) => {
                stopped = Some(error);
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
        runner
            .renamed
            .extend_from_slice(&settled.transfers[renamed_already..]);
        runner.send_progress().await;
    }
    match stopped.or(first_error) {
        Some(error) => settled.stopped(error),
        None => FileOperationCompletion::Succeeded(settled.outcome()),
    }
}

/// 跨盘移动放好了、源还没删的项。取消、退出时源一个不删，它们就不算移动过：两边都有，不会丢。
#[derive(Default)]
struct UnfinishedMoves {
    written: Arc<WrittenFilesystems>,
    moves: Vec<UnfinishedMove>,
}

struct UnfinishedMove {
    placed: Placed,
    moved: MovedSources,
}

/// 一项在目标那边放成了什么样。
enum Placed {
    /// 整个放好了，原来没有。
    New(CompletedTransfer),
    /// 整个放好了，换掉了、并进了原来就有的：不是多出来的，撤销时不能收走。
    OntoExisting(CompletedTransfer),
    /// 新建的文件夹，里面放了一部分就停了。移动时里面放好的那些照样要删源，重试时才只剩没放的。
    Part(PathBuf),
    /// 跳过了，或者一点都没放。
    Nothing,
}

impl UnfinishedMoves {
    /// 等目标盘写完，再删源。源删不掉的那一项也算做成了：东西已经在新地方，重做只会拿剩下的去换它。
    async fn finish(
        self,
        mut controls: FileOperationControls,
        settled: &mut SettledTransfers,
    ) -> Result<(), FileError> {
        let Self { written, moves } = self;
        let (placed, moved): (Vec<_>, Vec<_>) = moves
            .into_iter()
            .map(|UnfinishedMove { placed, moved }| (placed, moved))
            .unzip();
        let removed = async {
            written.flush(&mut controls).await?;
            controls.wait_until_running().await?;
            MovedSources::remove_all(moved, &controls).await
        };
        let removed = match removed.await {
            Ok(removed) => removed,
            Err(error) => {
                settled.leave_behind(placed);
                return Err(error);
            }
        };
        let (mut interrupted, mut first_error) = (None, None);
        for (placed, removed) in placed.into_iter().zip(removed) {
            match removed {
                // 还没开始删就停了，源还在：不算移动过。
                Err(error @ (FileError::Cancelled | FileError::ApplicationStopping)) => {
                    settled.leave_behind([placed]);
                    interrupted.get_or_insert(error);
                }
                removed => {
                    match placed {
                        Placed::New(transfer) | Placed::OntoExisting(transfer) => {
                            settled.transfers.push(transfer);
                        }
                        // 里面放好的源已经删了，这里是唯一的一份：不当成多出来的收走。
                        Placed::Part(_) | Placed::Nothing => {}
                    }
                    first_error = first_error.or(removed.err());
                }
            }
        }
        interrupted.or(first_error).map_or(Ok(()), Err)
    }
}

struct TransferRunner<'a> {
    progress: TransferProgress,
    last_sent_at: Option<Instant>,
    /// 移动好了、还没告诉界面的项：随进度一起发，界面立刻迁移路径、刷新列表。
    renamed: Vec<CompletedTransfer>,
    task_id: u64,
    output: &'a FileOperationEventSender,
}

impl TransferRunner<'_> {
    async fn send_progress_if_due(&mut self) {
        if progress_due(self.last_sent_at, Instant::now()) {
            self.send_progress().await;
        }
    }

    async fn send_progress(&mut self) {
        self.last_sent_at = Some(Instant::now());
        for moves in in_events(std::mem::take(&mut self.renamed)) {
            let task_id = self.task_id;
            let _ = self
                .output
                .send(FileOperationEvent::MovesRenamed { task_id, moves })
                .await;
        }
        let _ = self
            .output
            .send(FileOperationEvent::Progressed {
                task_id: self.task_id,
                update: self.progress.update(),
            })
            .await;
        send_incoming(self.output, self.task_id, self.progress.take_changes()).await;
    }
}

async fn send_incoming(
    output: &FileOperationEventSender,
    task_id: u64,
    changes: Vec<TransferEntrySnapshot>,
) {
    for changes in in_events(changes) {
        let _ = output
            .send(FileOperationEvent::IncomingChanged { task_id, changes })
            .await;
    }
}

/// 按 [`ITEMS_PER_EVENT`] 分成几条事件的。
fn in_events<T>(items: Vec<T>) -> impl Iterator<Item = Vec<T>> {
    let mut items = items.into_iter();
    std::iter::from_fn(move || {
        let event: Vec<T> = items.by_ref().take(ITEMS_PER_EVENT).collect();
        (!event.is_empty()).then_some(event)
    })
}

/// 已经放好的项；成功和中途停下用同一种结果：停下时它就是已完成的那部分。
struct SettledTransfers {
    history_eligibility: FileOperationHistoryEligibility,
    mode: QueuedTransferMode,
    transfers: Vec<CompletedTransfer>,
    left_behind: Vec<PathBuf>,
    metadata_loss: file_core::MetadataLossSummary,
}

impl SettledTransfers {
    /// 停下时源一个没删，目标那边的都是多出来的。
    fn leave_behind(&mut self, placed: impl IntoIterator<Item = Placed>) {
        for placed in placed {
            match placed {
                Placed::New(CompletedTransfer { target, .. }) | Placed::Part(target) => {
                    self.left_behind.push(target);
                }
                Placed::OntoExisting(_) | Placed::Nothing => {}
            }
        }
    }

    fn outcome(self) -> FileOperationOutcome {
        let Self {
            history_eligibility,
            mode,
            transfers,
            left_behind,
            metadata_loss,
        } = self;
        match mode {
            QueuedTransferMode::Copy => FileOperationOutcome::Copy {
                transfers,
                left_behind,
                history_eligibility,
                metadata_loss,
            },
            QueuedTransferMode::Move => FileOperationOutcome::Move {
                transfers,
                left_behind,
                history_eligibility,
                metadata_loss,
            },
        }
    }

    fn stopped(self, error: FileError) -> FileOperationCompletion {
        match error {
            FileError::Cancelled | FileError::ApplicationStopping => {
                FileOperationCompletion::Canceled(self.outcome())
            }
            error => FileOperationCompletion::Failed {
                error: file_error_text(&error),
                partial_outcome: self.outcome(),
            },
        }
    }
}

/// 数的时候界面显示“准备中 · 已扫描 N 项”。
async fn survey_transfers(
    requests: &[TransferRequest],
    controls: &FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<TransferSurvey, FileError> {
    let scanned = AtomicUsize::new(0);
    let survey = TransferSurvey::scan(requests, controls, &scanned);
    tokio::pin!(survey);
    let mut ticker = tokio::time::interval(BYTE_PROGRESS_UI_INTERVAL);
    let mut reported = 0;
    loop {
        tokio::select! {
            survey = &mut survey => return survey,
            _ = ticker.tick() => {
                let count = scanned.load(Ordering::Relaxed);
                if count != reported {
                    reported = count;
                    let _ = output
                        .send(FileOperationEvent::Scanned { task_id, scanned_items: count })
                        .await;
                }
            }
        }
    }
}

/// 动手前看目标盘放不放得下，放不下就停住问用户，一个字节都不写。
async fn wait_until_space_fits(
    survey: &TransferSurvey,
    controls: &FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<(), FileError> {
    while let Some(shortage) = survey.space_shortage().await {
        wait_for_space(shortage, controls, task_id, output).await?;
    }
    Ok(())
}

/// 放不下：界面把任务暂停、弹框。恢复运行（重试）就返回，由调用方重新算；取消就按取消收尾，没人能答就是
/// 放不下、做不成。
pub(crate) async fn wait_for_space(
    shortage: SpaceShortage,
    controls: &FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<(), FileError> {
    let ask = async {
        let _ = output
            .send(FileOperationEvent::SpaceShortage {
                task_id,
                shortage: shortage.clone(),
            })
            .await;
    };
    match controls.clone().ask_and_wait_for_resume(ask).await {
        Err(FileError::ApplicationStopping) => Err(FileError::NotEnoughSpace(shortage)),
        answered => answered,
    }
}

/// 搬运策略（克隆 / 内核快拷 / 用户态）和并行度取决于目标盘：同一个目标目录只探测一次，
/// 同一任务的各项共享设备能力的结论。拿不到目标目录设备号的不探测，低层按文件现场探测。
async fn strategy_engines(
    transfers: &[QueuedTransfer],
) -> HashMap<PathBuf, Arc<TransferStrategyEngine>> {
    let mut engines = HashMap::new();
    for transfer in transfers {
        let parent = target_parent(&transfer.target);
        if engines.contains_key(parent) {
            continue;
        }
        if let Ok(metadata) = tokio::fs::metadata(parent).await {
            let device = std::os::unix::fs::MetadataExt::dev(&metadata);
            engines.insert(
                parent.to_path_buf(),
                Arc::new(TransferStrategyEngine::probe(device, parent)),
            );
        }
    }
    engines
}

fn target_parent(target: &Path) -> &Path {
    target.parent().unwrap_or(target)
}

/// 覆盖（替换、合并）过的传输撤销不回去：被盖掉的东西已经没了。
fn history_safe_transfer(transfer: &QueuedTransfer) -> bool {
    matches!(
        transfer.conflict_strategy,
        TransferConflictStrategy::Fail
            | TransferConflictStrategy::KeepBoth
            | TransferConflictStrategy::Skip
    )
}

impl QueuedTransferMode {
    fn operation(self) -> TransferOperation {
        match self {
            Self::Copy => TransferOperation::Copy,
            Self::Move => TransferOperation::Move,
        }
    }
}

#[cfg(test)]
#[path = "transfers_tests.rs"]
mod tests;
