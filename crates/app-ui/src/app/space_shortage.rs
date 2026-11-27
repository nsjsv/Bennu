//! 目标盘放不下：任务停在原地（一个字节都还没写），框里问「重试」还是「取消」。重试就让任务
//! 接着跑，它会重新算一次，还不够会再发一次；取消、关掉框都按取消收尾。

use file_core::SpaceShortage;
use iced::Task;

use super::FileBrowser;
use crate::model::Message;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpaceShortagePrompt {
    pub(crate) task_id: u64,
    pub(crate) shortage: SpaceShortage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpaceShortageAnswer {
    Retry,
    Cancel,
}

impl FileBrowser {
    pub(super) fn accept_space_shortage(
        &mut self,
        task_id: u64,
        shortage: SpaceShortage,
    ) -> Task<Message> {
        self.operation_queue.pause(task_id);
        self.space_shortage = Some(SpaceShortagePrompt { task_id, shortage });
        self.continue_file_operation_persistence()
    }

    pub(super) fn answer_space_shortage(&mut self, answer: SpaceShortageAnswer) -> Task<Message> {
        let Some(prompt) = self.space_shortage.take() else {
            return Task::none();
        };
        match answer {
            SpaceShortageAnswer::Retry => {
                self.operation_queue.resume(prompt.task_id);
                self.continue_file_operation_persistence()
            }
            SpaceShortageAnswer::Cancel => {
                self.operation_queue.cancel(prompt.task_id);
                Task::batch([
                    self.continue_file_operation_persistence(),
                    self.launch_ready_driver(),
                ])
            }
        }
    }

    /// 任务在别处结束了（任务面板里取消等）：框跟着关。
    pub(super) fn close_space_shortage_of(&mut self, task_id: u64) {
        if self
            .space_shortage
            .as_ref()
            .is_some_and(|prompt| prompt.task_id == task_id)
        {
            self.space_shortage = None;
        }
    }
}

#[cfg(test)]
#[path = "space_shortage_tests.rs"]
mod tests;
