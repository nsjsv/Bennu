//! 驱动签发与别的进程的任务。
//!
//! 驱动者是界面侧的 `Task::stream`(app-ui 的 `file_operation_driver_task`):它要么发出结束消息,
//! 要么整个进程没了(release 是 panic = "abort"),所以这里只管签发,不检测它死没死。
//! 别的进程退出后留下的未完成任务由任务锁叫醒:拿不到锁就阻塞等它被放手,持有进程退出时内核
//! 放锁,醒来后复用启动恢复路径按锁仲裁认领。全程没有定时扫描。

use std::hash::{Hash, Hasher};

use super::*;

/// 一条被别的进程拿着锁的可恢复任务:等它放手再认领。
///
/// `generation` 每次重新登记都变,订阅身份随之变化:醒过一次的旧等待不会再醒,
/// 重新登记(比如醒来后锁又被第三个进程抢先)必须换一个新的等待。
#[derive(Debug, Clone)]
pub struct ForeignTaskWait {
    store: TaskQueueStore,
    pub stored_task_id: u64,
    pub generation: u64,
}

impl Hash for ForeignTaskWait {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.store.db_path().hash(state);
        self.stored_task_id.hash(state);
        self.generation.hash(state);
    }
}

impl ForeignTaskWait {
    /// 阻塞到持锁进程放手;调用方要放在不会拖住退出的线程上。
    pub fn wait_for_release(&self) -> Result<(), String> {
        self.store
            .wait_for_recoverable_task_runner_release(self.stored_task_id)
            .map_err(storage_error)
    }
}

impl FileOperationQueue {
    /// 签发驱动者:第一个 Running/Canceling 且尚未签发的任务。恢复出的 Canceling 任务也要一个
    /// 驱动者——取消协议只能靠它收敛到终态,不签发就会永远停在取消中。
    pub fn poll_driver_launch(&mut self) -> Option<RunningFileOperation> {
        let position = self.tasks.iter().position(|task| {
            !task.driver_running
                && matches!(
                    task.status,
                    FileOperationStatus::Running | FileOperationStatus::Canceling
                )
                && (!task.operation.uses_recovery_journal() || task.stored_id.is_some())
        })?;
        let task = &mut self.tasks[position];
        task.driver_running = true;
        Some(RunningFileOperation {
            id: task.id,
            stored_id: task.stored_id,
            operation: task.operation.clone(),
            controls: FileOperationControls::new(
                task.cancel.clone(),
                task.run_state_receiver.clone(),
            ),
            store: self.store.clone(),
        })
    }

    /// 当前要等的外来任务;每条对应界面侧一个阻塞等待。
    pub fn foreign_task_waits(&self) -> Vec<ForeignTaskWait> {
        let Some(store) = &self.store else {
            return Vec::new();
        };
        self.foreign_tasks
            .iter()
            .map(|(&stored_task_id, &generation)| ForeignTaskWait {
                store: store.clone(),
                stored_task_id,
                generation,
            })
            .collect()
    }

    /// 任务库有写入(或刚开始监视):找新出现的、别的进程留下或正拿着的可恢复任务。
    ///
    /// 库被写得很频繁(本进程的进度、会话也写这里),所以先只读任务 id,只有不认识的那几条
    /// 才读内容。库里只有可恢复任务:它们有锁,锁能证明持有进程是否还活着。
    pub fn adopt_foreign_tasks(&mut self) -> Option<String> {
        let store = self.store.clone()?;
        let unfinished = match store.read_task_ids() {
            Ok(unfinished) => unfinished,
            Err(error) => return Some(storage_error(error)),
        };
        // 持有进程已把任务做完(或删掉)的,不再等。
        self.foreign_tasks.retain(|id, _| unfinished.contains(id));
        let mut errors = None;
        for id in unfinished {
            let known = self.foreign_tasks.contains_key(&id)
                || self.tasks.iter().any(|task| task.stored_id == Some(id));
            if known {
                continue;
            }
            match store.read_task(id) {
                Ok(Some(stored_task)) if stored_operation_is_resumable(&stored_task.operation) => {
                    errors = combine_storage_errors(errors, self.restore_stored_task(stored_task));
                }
                Ok(_) => {}
                Err(error) => {
                    errors = combine_storage_errors(errors, Some(storage_error(error)));
                }
            }
        }
        self.start_next();
        errors
    }

    /// 等待醒来:持锁进程放手了。认领仍按锁仲裁,被第三个进程抢先时会重新登记等待。
    pub fn accept_foreign_task_release(
        &mut self,
        stored_task_id: u64,
        generation: u64,
    ) -> Option<String> {
        if self.foreign_tasks.get(&stored_task_id) != Some(&generation) {
            return None;
        }
        self.foreign_tasks.remove(&stored_task_id);
        let store = self.store.clone()?;
        let stored_task = match store.read_task(stored_task_id) {
            Ok(stored_task) => stored_task?,
            Err(error) => return Some(storage_error(error)),
        };
        let error = self.restore_stored_task(stored_task);
        self.start_next();
        error
    }

    pub(super) fn wait_for_foreign_task(&mut self, stored_task_id: u64) {
        self.next_foreign_wait_generation += 1;
        self.foreign_tasks
            .insert(stored_task_id, self.next_foreign_wait_generation);
    }
}
