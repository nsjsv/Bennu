//! 复制、复制副本、移动：先给「保留两者」的项定名、数一遍（进度总数、空间检查），
//! 再按目标盘的并行度同时做顶层各项。
//! 不写状态库；中途崩溃就停在那，已经放好的留着，没写完的文件是它的 `.part`。
//! 一项出错不拦其它项：能做的都做完，最后按第一个错误收尾，已完成的照常进入部分结果。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use file_core::{
    claim_keep_both_targets, copy_path_with_options, move_path_with_options, CopiedTarget,
    FileError, FileOperationControls, FileTransferOptions, SpaceShortage, TransferConflictStrategy,
    TransferOperation, TransferRequest, TransferStrategyEngine, TransferSurvey,
};

use crate::events::space_shortage_reason;
use crate::{
    CompletedTransfer, FileOperationCompletion, FileOperationEvent, FileOperationEventSender,
    FileOperationHistoryEligibility, FileOperationOutcome, QueuedTransfer, TransferEntryChange,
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
            NoSpace::Interrupted(error) => settled.stopped(error),
            NoSpace::Unanswered(shortage) => FileOperationCompletion::Failed {
                error: space_shortage_reason(&shortage),
                partial_outcome: settled.outcome(),
            },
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
    let parallelism = engines
        .values()
        .map(|engine| engine.parallelism())
        .max()
        .unwrap_or(1);
    let (progress_sender, mut progress_events) = tokio::sync::mpsc::unbounded_channel();
    let mut running = tokio::task::JoinSet::new();
    let mut pending = transfers.iter().cloned().enumerate();
    let mut first_error: Option<FileError> = None;
    let mut stopped: Option<FileError> = None;
    loop {
        while stopped.is_none() && running.len() < parallelism {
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
            running.spawn(async move {
                let placed = match mode {
                    QueuedTransferMode::Copy => {
                        copy_path_with_options(&transfer.source, &transfer.target, options).await
                    }
                    QueuedTransferMode::Move => {
                        move_path_with_options(&transfer.source, &transfer.target, options).await
                    }
                };
                (index, transfer.source, placed)
            });
        }
        tokio::select! {
            Some(event) = progress_events.recv() => {
                runner.progress.observe(&event);
                runner.send_progress_if_due().await;
            }
            finished = running.join_next() => {
                let Some(finished) = finished else { break };
                let Ok((index, source, placed)) = finished else { continue };
                // 这一项的进度事件都先算进去，再结算它。
                while let Ok(event) = progress_events.try_recv() {
                    runner.progress.observe(&event);
                }
                runner.progress.settle(index);
                match placed {
                    Ok(CopiedTarget { target: Some(target), metadata_loss }) => {
                        let transfer = CompletedTransfer { source, target };
                        if mode == QueuedTransferMode::Move {
                            runner.renamed.push(transfer.clone());
                        }
                        settled.transfers.push(transfer);
                        settled.metadata_loss.absorb(metadata_loss);
                    }
                    Ok(CopiedTarget { target: None, .. }) => {}
                    Err(error @ (FileError::Cancelled | FileError::ApplicationStopping)) => {
                        stopped.get_or_insert(error);
                    }
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                }
                runner.send_progress_if_due().await;
            }
        }
    }
    runner.send_progress().await;
    match stopped.or(first_error) {
        Some(error) => settled.stopped(error),
        None => FileOperationCompletion::Succeeded(settled.outcome()),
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
        if !self.renamed.is_empty() {
            let _ = self
                .output
                .send(FileOperationEvent::MovesRenamed {
                    task_id: self.task_id,
                    moves: std::mem::take(&mut self.renamed),
                })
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
    changes: Vec<TransferEntryChange>,
) {
    if changes.is_empty() {
        return;
    }
    let _ = output
        .send(FileOperationEvent::IncomingChanged { task_id, changes })
        .await;
}

/// 已经放好的项；成功和中途停下用同一种结果：停下时它就是已完成的那部分。
struct SettledTransfers {
    history_eligibility: FileOperationHistoryEligibility,
    mode: QueuedTransferMode,
    transfers: Vec<CompletedTransfer>,
    metadata_loss: file_core::MetadataLossSummary,
}

impl SettledTransfers {
    fn outcome(self) -> FileOperationOutcome {
        let Self {
            history_eligibility,
            mode,
            transfers,
            metadata_loss,
        } = self;
        match mode {
            QueuedTransferMode::Copy => FileOperationOutcome::Copy {
                transfers,
                history_eligibility,
                metadata_loss,
            },
            QueuedTransferMode::Move => FileOperationOutcome::Move {
                transfers,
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
                error: error.to_string(),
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

/// 动手前看目标盘放不放得下。放不下就停住问用户，一个字节都不写：界面把任务暂停、弹框；
/// 恢复运行（重试）就重新算，取消就按取消收尾，没人能答就是放不下、做不成。
async fn wait_until_space_fits(
    survey: &TransferSurvey,
    controls: &FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<(), NoSpace> {
    let mut controls = controls.clone();
    while let Some(shortage) = survey.space_shortage().await {
        let ask = async {
            let _ = output
                .send(FileOperationEvent::SpaceShortage {
                    task_id,
                    shortage: shortage.clone(),
                })
                .await;
        };
        match controls.ask_and_wait_for_resume(ask).await {
            Ok(()) => {}
            Err(FileError::ApplicationStopping) => return Err(NoSpace::Unanswered(shortage)),
            Err(error) => return Err(NoSpace::Interrupted(error)),
        }
    }
    Ok(())
}

/// 等地方时停下的原因。
enum NoSpace {
    Interrupted(FileError),
    Unanswered(SpaceShortage),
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
