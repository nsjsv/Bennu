//! 整包解压、检查压缩包之前，先看打不打得开。打得开的直接排进任务；要密码的弹框问，一次问一个，
//! 其余要密码的排在后面等着，问完（或取消）一个接着问下一个。
//!
//! 每个压缩包各走各的：以前「正在检查」和「问密码」共用一个对话框状态，多选几个包一起解时，
//! 后开始的把先开始的挤掉，只有一个真的解了。

use std::collections::VecDeque;
use std::fmt;
use std::path::Path;

use crate::task::Task;
use file_core::{ArchiveCheckRequest, ArchiveExtractionRequest, ArchivePassword};

use super::archive_password::ArchivePasswordDraft;
use super::FileBrowser;
use crate::commands::inspect_archive_command;
use crate::model::Message;
use file_operations::QueuedFileOperation;

/// 对一个压缩包要做的事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ArchiveJob {
    Extract(ArchiveExtractionRequest),
    Check(ArchiveCheckRequest),
}

impl ArchiveJob {
    pub(crate) fn archive(&self) -> &Path {
        match self {
            Self::Extract(request) => &request.archive,
            Self::Check(request) => &request.archive,
        }
    }

    pub(crate) fn password(&self) -> Option<&ArchivePassword> {
        match self {
            Self::Extract(request) => request.password.as_ref(),
            Self::Check(request) => request.password.as_ref(),
        }
    }

    fn with_password(&self, password: Option<ArchivePassword>) -> Self {
        match self {
            Self::Extract(request) => Self::Extract(request.with_password(password)),
            Self::Check(request) => Self::Check(ArchiveCheckRequest {
                archive: request.archive.clone(),
                password,
            }),
        }
    }

    fn into_operation(self) -> QueuedFileOperation {
        match self {
            Self::Extract(request) => QueuedFileOperation::ExtractArchive { request },
            Self::Check(request) => QueuedFileOperation::CheckArchive { request },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ArchiveExtractionInspection {
    Ready,
    PasswordRequired,
    InvalidPassword,
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) enum ArchiveExtractionMessage {
    PasswordChanged(ArchivePasswordDraft),
    Submitted,
    Inspected {
        job: ArchiveJob,
        outcome: ArchiveExtractionInspection,
    },
}

/// 问密码的对话框：正在问的那个压缩包，和后面也要密码、等着问的。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArchiveExtractionState {
    job: ArchiveJob,
    password: ArchivePasswordDraft,
    validation_error: Option<String>,
    /// 填好的密码正在核对，核对完之前不能再提交。
    checking_password: bool,
    waiting: VecDeque<ArchiveJob>,
}

impl ArchiveExtractionState {
    fn asking(job: ArchiveJob, waiting: VecDeque<ArchiveJob>) -> Self {
        Self {
            job,
            password: ArchivePasswordDraft::new(String::new()),
            validation_error: None,
            checking_password: false,
            waiting,
        }
    }

    pub(crate) fn job(&self) -> &ArchiveJob {
        &self.job
    }

    pub(crate) fn password(&self) -> &ArchivePasswordDraft {
        &self.password
    }

    pub(crate) fn validation_error(&self) -> Option<&str> {
        self.validation_error.as_deref()
    }

    pub(crate) fn is_checking_password(&self) -> bool {
        self.checking_password
    }

    fn update_password(&mut self, password: ArchivePasswordDraft) {
        if !self.checking_password {
            self.password = password;
            self.validation_error = None;
        }
    }

    fn check_password(&mut self, job: ArchiveJob) {
        self.job = job;
        self.checking_password = true;
        self.validation_error = None;
    }

    /// 再问一遍这一个（没填、填错）。
    fn ask_again(&mut self, job: ArchiveJob, validation_error: Option<String>) {
        self.job = job;
        self.checking_password = false;
        self.validation_error = validation_error;
    }

    /// 也要密码：排到后面，同一个压缩包的同一件事不重复排。
    fn wait_for(&mut self, job: ArchiveJob) {
        if self.job != job && !self.waiting.contains(&job) {
            self.waiting.push_back(job);
        }
    }

    /// 这一个问完了：接着问排在后面的下一个，没有了就关掉。
    fn next(self) -> Option<Self> {
        let mut waiting = self.waiting;
        waiting.pop_front().map(|job| Self::asking(job, waiting))
    }
}

impl fmt::Debug for ArchiveExtractionState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArchiveExtractionState")
            .field("job", &self.job)
            .field("password", &self.password)
            .field("validation_error", &self.validation_error)
            .field("checking_password", &self.checking_password)
            .field("waiting", &self.waiting)
            .finish()
    }
}

impl FileBrowser {
    /// 开始对一个压缩包做事：先看打不打得开。
    pub(super) fn start_archive_job(&mut self, job: ArchiveJob) -> Task<Message> {
        inspect_archive_command(job)
    }

    pub(super) fn handle_archive_extraction_message(
        &mut self,
        message: ArchiveExtractionMessage,
    ) -> Task<Message> {
        match message {
            ArchiveExtractionMessage::PasswordChanged(password) => {
                if let Some(state) = self.archive_extraction.as_mut() {
                    state.update_password(password);
                }
                Task::none()
            }
            ArchiveExtractionMessage::Submitted => self.submit_archive_extraction_password(),
            ArchiveExtractionMessage::Inspected { job, outcome } => {
                self.accept_archive_job_inspection(job, outcome)
            }
        }
    }

    fn submit_archive_extraction_password(&mut self) -> Task<Message> {
        let Some(state) = self.archive_extraction.as_mut() else {
            return Task::none();
        };
        if state.is_checking_password() {
            return Task::none();
        }
        let Some(password) = state.password.to_archive_password() else {
            let job = state.job.clone();
            state.ask_again(job, Some(tr!("Enter the archive password.")));
            return Task::none();
        };

        let job = state.job.with_password(Some(password));
        state.check_password(job.clone());
        inspect_archive_command(job)
    }

    fn accept_archive_job_inspection(
        &mut self,
        job: ArchiveJob,
        outcome: ArchiveExtractionInspection,
    ) -> Task<Message> {
        let asked = self
            .archive_extraction
            .as_ref()
            .is_some_and(|state| state.job == job);
        match outcome {
            ArchiveExtractionInspection::Ready => {
                if asked {
                    self.advance_archive_password_prompt();
                }
                self.enqueue_file_operation(job.into_operation())
            }
            ArchiveExtractionInspection::PasswordRequired => {
                let job = job.with_password(None);
                match self.archive_extraction.as_mut() {
                    Some(state) if asked => state.ask_again(job, None),
                    Some(state) => state.wait_for(job),
                    None => {
                        self.archive_extraction =
                            Some(ArchiveExtractionState::asking(job, VecDeque::new()));
                    }
                }
                Task::none()
            }
            ArchiveExtractionInspection::InvalidPassword => {
                if let Some(state) = self.archive_extraction.as_mut().filter(|_| asked) {
                    state.ask_again(job, Some(tr!("Incorrect password. Try again.")));
                }
                Task::none()
            }
            ArchiveExtractionInspection::Failed(error) => {
                if asked {
                    self.advance_archive_password_prompt();
                }
                self.show_global_error(error);
                Task::none()
            }
        }
    }

    /// 问密码的框关掉（问完、取消）：排在后面的接着问。
    pub(super) fn advance_archive_password_prompt(&mut self) {
        self.archive_extraction = self
            .archive_extraction
            .take()
            .and_then(ArchiveExtractionState::next);
    }

    pub(super) fn clear_state_for_archive_extraction(&mut self) {
        self.context_menu = None;
        self.open_with = None;
        self.archive_creation = None;
        self.destructive_action_confirmation = None;
        self.transfer_conflict = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();
        self.cancel_file_drag_interaction();
        self.sidebar_bookmark_drag = None;
        self.sidebar_bookmark_drop_slot = None;
        self.selection_marquee = None;
        let _ = self.cancel_address_editing();
        self.renaming = None;
        self.dismiss_global_error();
        // 成员密码弹窗与整包解压弹窗同为模态,二者互斥:任何一个打开时
        // 都要把另一个清掉。成员密码弹窗入口也复用本方法完成同一清理。
        self.archive_member_password = None;
    }
}
