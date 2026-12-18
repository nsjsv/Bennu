//! 任务行上能做的事：右键菜单、点做完的行去看结果、失败的再试一次。

use std::path::PathBuf;

use file_operations::{FileOperationStatus, Landing};
use crate::task::Task;

use super::FileBrowser;
use crate::model::{ContextMenuState, FileOperationMenuState, Message, NavigationMode};

impl FileBrowser {
    pub(super) fn open_file_operation_menu(&mut self, task_id: u64) {
        let Some(task) = self
            .operation_queue
            .tasks()
            .iter()
            .find(|task| task.id == task_id)
        else {
            return;
        };
        self.context_menu = Some(ContextMenuState::FileOperation(FileOperationMenuState {
            position: self.cursor_or_origin(),
            task_id,
            opens_landing: task.status == FileOperationStatus::Completed
                && task.landing != Landing::Nowhere,
            retries: task.retry.is_some(),
        }));
    }

    /// 手动清掉行之后：清空了就把列表收起来。圆钮这时已经藏了，留着的「没有任务」够不着也
    /// 关不掉。重试不走这里：它清掉旧行马上放进新的，列表要开着。
    pub(super) fn close_task_panel_once_empty(&mut self) {
        if crate::operation_queue_view::task_list_is_empty(
            &self.operation_queue,
            &self.transfer_tasks,
        ) {
            self.operation_queue.close_panel();
        }
    }

    /// 结果所在的文件夹在当前标签打开，同一文件夹里的结果都选中；进了回收站的打开回收站。
    pub(super) fn open_file_operation_landing(&mut self, task_id: u64) -> Task<Message> {
        self.context_menu = None;
        let Some(landing) = self
            .operation_queue
            .tasks()
            .iter()
            .find(|task| task.id == task_id && task.status == FileOperationStatus::Completed)
            .map(|task| task.landing.clone())
        else {
            return Task::none();
        };
        match landing {
            Landing::Entries(paths) => {
                let Some(folder) = paths.first().and_then(|path| path.parent()) else {
                    return Task::none();
                };
                let folder = folder.to_path_buf();
                let in_folder = paths
                    .into_iter()
                    .filter(|path| path.parent() == Some(folder.as_path()))
                    .collect::<Vec<PathBuf>>();
                self.operation_queue.close_panel();
                let navigation = self.navigate_unless_there(folder);
                self.select_operation_result_paths(in_folder);
                navigation
            }
            Landing::Trash => {
                self.operation_queue.close_panel();
                self.open_trash_view(NavigationMode::RecordHistory)
            }
            Landing::Nowhere => Task::none(),
        }
    }

    /// 只做没做成的部分；这一行随之清掉，新任务照常记撤销。
    pub(super) fn retry_file_operation(&mut self, task_id: u64) -> Task<Message> {
        self.context_menu = None;
        let Some(retry) = self
            .operation_queue
            .tasks()
            .iter()
            .find(|task| task.id == task_id && task.status == FileOperationStatus::Failed)
            .and_then(|task| task.retry.clone())
        else {
            return Task::none();
        };
        self.operation_queue.clear_terminal_task(task_id);
        self.enqueue_file_operation(retry)
    }

    /// 已经在这个文件夹里就不再进一次（不多一条后退记录、不重读）。
    fn navigate_unless_there(&mut self, folder: PathBuf) -> Task<Message> {
        if self.tab().current_directory() == Some(folder.as_path()) {
            return Task::none();
        }
        self.navigate_to(folder, NavigationMode::RecordHistory)
    }
}

#[cfg(test)]
#[path = "file_operation_rows_tests.rs"]
mod tests;
