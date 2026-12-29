//! 文件操作编排：任务队列、复制移动的驱动、结算与执行。
//! 界面包只负责发起操作、展示进度与结果，不实现这些逻辑。

// 执行器的步骤函数各自显式接收任务上下文（控制句柄、恢复日志、事件通道、进度累加器）。
// 这条放行随代码从 app-ui 原样搬来；打包成参数结构只会换个地方列出同样的字段。
#![allow(clippy::too_many_arguments)]

// 队列里的状态文案、任务标题直接写 tr!/tr_in!。
#[macro_use]
extern crate bennu_localization;

mod events;
mod executor;
mod file_error_text;
mod outcome;
mod progress;
mod progress_rate;
mod queue;

pub use events::{
    space_shortage_reason, FileOperationEvent, FileOperationEventSender,
    FILE_OPERATION_EVENT_CAPACITY,
};
pub use executor::{
    check_administrator_transfer_conflicts, program_exit_reason, run_file_operation,
    tag_access_error_text,
};
pub use file_error_text::{access_error_text, file_error_text};
pub use outcome::{
    completed_migrations_change_path, completed_migrations_leaving_directory_tree,
    completed_migrations_move_within_directory_tree, completed_migrations_touch_directory_tree,
    path_after_completed_migrations, CompletedPathMigration, CompletedPathMigrations,
    CompletedTransfer, FileOperationCompletion, FileOperationHistoryEligibility,
    FileOperationOutcome, KeptNewFolder, Landing, RenameRejection,
};
pub use progress::{
    CurrentFileProgress, FileOperationProgress, FileOperationProgressUpdate, TransferEntrySnapshot,
    TransferEntrySnapshotState,
};
pub use progress_rate::ProgressRate;
// 队列的公开面就是它自己声明为 pub 的那些项（模块私有细节仍是 pub(super)）。
pub use queue::*;
