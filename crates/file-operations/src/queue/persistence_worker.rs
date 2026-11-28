use std::sync::Arc;

use bennu_state::{
    RecoverableTaskRunnerLease, StoredOperation, StoredProgress, StoredTaskStatus, TaskQueueStore,
};

/// 改一条还活着的记录：`Update` 只改；`PreserveRecovery` 记成等下次启动接着做，并放掉运行锁。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatePersistence {
    Update,
    PreserveRecovery,
}

#[derive(Debug, Clone)]
pub enum PersistenceEffect {
    None,
    DeleteUiTasks(Vec<u64>),
    FinishedTaskDeleted { stored_task_id: u64 },
    ReleaseRecoverableRunnerLease { stored_task_id: u64 },
}

pub enum FileOperationPersistenceAction {
    Insert {
        ui_task_id: u64,
        store: TaskQueueStore,
        operation: StoredOperation,
    },
    UpdateStatus {
        store: TaskQueueStore,
        stored_task_id: u64,
        status: StoredTaskStatus,
    },
    UpdateState {
        store: TaskQueueStore,
        stored_task_id: u64,
        status: StoredTaskStatus,
        progress: StoredProgress,
        error: Option<String>,
        persistence: TaskStatePersistence,
    },
    /// 任务到了终态：记录连同日志、清单删掉。
    DeleteFinishedTask {
        store: TaskQueueStore,
        stored_task_id: u64,
    },
    DeleteTasks {
        store: TaskQueueStore,
        stored_task_ids: Vec<u64>,
        ui_task_ids: Vec<u64>,
    },
}

#[derive(Debug, Clone)]
enum PersistenceWorkerFailureTarget {
    Insert { ui_task_id: u64 },
    Mutation(PersistenceEffect),
}

impl PersistenceWorkerFailureTarget {
    fn completion(self, error: tokio::task::JoinError) -> FileOperationPersistenceCompletion {
        let error = format!("File operation queue persistence worker failed: {error}");
        match self {
            Self::Insert { ui_task_id } => FileOperationPersistenceCompletion::Insert {
                ui_task_id,
                outcome: Err(error),
            },
            Self::Mutation(effect) => FileOperationPersistenceCompletion::Mutation {
                effect,
                outcome: Err(error),
            },
        }
    }
}

pub struct FileOperationPersistenceRequest {
    pub request_id: u64,
    pub action: FileOperationPersistenceAction,
}

#[derive(Debug, Clone)]
pub struct PersistedFileOperation {
    pub ui_task_id: u64,
    pub stored_task_id: u64,
    pub runner_lease: Arc<RecoverableTaskRunnerLease>,
}

#[derive(Debug, Clone)]
pub enum FileOperationPersistenceCompletion {
    Insert {
        ui_task_id: u64,
        outcome: Result<PersistedFileOperation, String>,
    },
    Mutation {
        effect: PersistenceEffect,
        outcome: Result<(), String>,
    },
}

#[derive(Debug, Clone)]
pub struct FileOperationPersistenceOutcome {
    pub request_id: u64,
    pub completion: FileOperationPersistenceCompletion,
}

/// 在阻塞线程上执行一条持久化请求；线程本身崩溃时也回一份失败回执，队列据此收尾。
pub async fn run_file_operation_persistence(
    request: FileOperationPersistenceRequest,
) -> FileOperationPersistenceOutcome {
    let request_id = request.request_id;
    let worker_failure_target = persistence_worker_failure_target(&request.action);
    tokio::task::spawn_blocking(move || execute_file_operation_persistence(request))
        .await
        .unwrap_or_else(|error| FileOperationPersistenceOutcome {
            request_id,
            completion: worker_failure_target.completion(error),
        })
}

pub fn execute_file_operation_persistence(
    request: FileOperationPersistenceRequest,
) -> FileOperationPersistenceOutcome {
    let request_id = request.request_id;
    let completion = match request.action {
        FileOperationPersistenceAction::Insert {
            ui_task_id,
            store,
            operation,
        } => FileOperationPersistenceCompletion::Insert {
            ui_task_id,
            outcome: store
                .insert_claimed_recoverable_transfer_task(&operation)
                .map(|claimed| PersistedFileOperation {
                    ui_task_id,
                    stored_task_id: claimed.task_id,
                    runner_lease: Arc::new(claimed.runner_lease),
                })
                .map_err(storage_error),
        },
        FileOperationPersistenceAction::UpdateStatus {
            store,
            stored_task_id,
            status,
        } => FileOperationPersistenceCompletion::Mutation {
            effect: PersistenceEffect::None,
            outcome: store
                .update_status(stored_task_id, status)
                .map_err(storage_error),
        },
        FileOperationPersistenceAction::UpdateState {
            store,
            stored_task_id,
            status,
            progress,
            error,
            persistence,
        } => FileOperationPersistenceCompletion::Mutation {
            effect: persistence_effect(persistence, stored_task_id),
            outcome: store
                .update_task_state(stored_task_id, status, progress, error.as_deref())
                .map_err(storage_error),
        },
        FileOperationPersistenceAction::DeleteFinishedTask {
            store,
            stored_task_id,
        } => FileOperationPersistenceCompletion::Mutation {
            effect: PersistenceEffect::FinishedTaskDeleted { stored_task_id },
            outcome: store
                .delete_recoverable_transfer_task(stored_task_id)
                .map_err(storage_error),
        },
        FileOperationPersistenceAction::DeleteTasks {
            store,
            stored_task_ids,
            ui_task_ids,
        } => FileOperationPersistenceCompletion::Mutation {
            effect: PersistenceEffect::DeleteUiTasks(ui_task_ids),
            outcome: store.delete_tasks(&stored_task_ids).map_err(storage_error),
        },
    };
    FileOperationPersistenceOutcome {
        request_id,
        completion,
    }
}

fn persistence_worker_failure_target(
    action: &FileOperationPersistenceAction,
) -> PersistenceWorkerFailureTarget {
    match action {
        FileOperationPersistenceAction::Insert { ui_task_id, .. } => {
            PersistenceWorkerFailureTarget::Insert {
                ui_task_id: *ui_task_id,
            }
        }
        FileOperationPersistenceAction::UpdateState {
            stored_task_id,
            persistence,
            ..
        } => PersistenceWorkerFailureTarget::Mutation(persistence_effect(
            *persistence,
            *stored_task_id,
        )),
        FileOperationPersistenceAction::DeleteFinishedTask { stored_task_id, .. } => {
            PersistenceWorkerFailureTarget::Mutation(PersistenceEffect::FinishedTaskDeleted {
                stored_task_id: *stored_task_id,
            })
        }
        FileOperationPersistenceAction::DeleteTasks { ui_task_ids, .. } => {
            PersistenceWorkerFailureTarget::Mutation(PersistenceEffect::DeleteUiTasks(
                ui_task_ids.clone(),
            ))
        }
        FileOperationPersistenceAction::UpdateStatus { .. } => {
            PersistenceWorkerFailureTarget::Mutation(PersistenceEffect::None)
        }
    }
}

fn persistence_effect(persistence: TaskStatePersistence, stored_task_id: u64) -> PersistenceEffect {
    match persistence {
        TaskStatePersistence::Update => PersistenceEffect::None,
        TaskStatePersistence::PreserveRecovery => {
            PersistenceEffect::ReleaseRecoverableRunnerLease { stored_task_id }
        }
    }
}

fn storage_error(error: impl std::fmt::Display) -> String {
    tr!("File operation queue storage failed: %1", error)
}
