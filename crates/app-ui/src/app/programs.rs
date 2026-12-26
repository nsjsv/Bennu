//! 运行程序和脚本：双击没有程序认领的程序先问一句，右键「运行」直接跑。

use std::path::{Path, PathBuf};

use file_core::mime::{MimeDatabase, TypeName};

use super::global_error::GlobalErrorSource;
use super::FileBrowser;
use crate::commands::{run_file_command, run_offered_program_command, OfferedProgram};
use crate::model::Message;
use crate::task::Task;

/// 程序、脚本在类型库里都是它的子类。
const EXECUTABLE: &str = "application/x-executable";

#[derive(Debug, Clone)]
pub(crate) enum ProgramMessage {
    /// 双击的是个没有程序认领的程序。
    Offered(OfferedProgram),
    OfferAccepted,
    OfferDeclined,
    RunRequested(PathBuf),
    /// 起来了，或者没起来、一起来就出错退了。
    Started(Result<(), String>),
}

impl FileBrowser {
    pub(super) fn handle_program_message(&mut self, message: ProgramMessage) -> Task<Message> {
        match message {
            ProgramMessage::Offered(program) => {
                self.offered_program = Some(program);
                Task::none()
            }
            ProgramMessage::OfferAccepted => {
                self.retract_global_error(GlobalErrorSource::Launch);
                self.offered_program
                    .take()
                    .map_or_else(Task::none, run_offered_program_command)
            }
            ProgramMessage::OfferDeclined => {
                self.offered_program = None;
                Task::none()
            }
            ProgramMessage::RunRequested(path) => {
                self.retract_global_error(GlobalErrorSource::Launch);
                run_file_command(path, self.terminal_emulator.clone())
            }
            ProgramMessage::Started(Ok(())) => Task::none(),
            ProgramMessage::Started(Err(reason)) => {
                self.show_global_error_from(GlobalErrorSource::Launch, reason);
                Task::none()
            }
        }
    }

    /// 只选了这一个，是程序或脚本（没有后缀的看不出来，也算），有执行权限。Windows 的盘挂上来
    /// 什么都有执行权限，所以要看类型；网络位置上的不直接跑。
    pub(in crate::app) fn is_runnable(&self, path: &Path) -> bool {
        self.is_the_only_file_chosen(path)
            && !self.selection_traits().some_on_network
            && matches!(self.selection_traits().types[..], [Some(name)] if may_be_runnable(name))
            && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
    }
}

fn may_be_runnable(name: TypeName) -> bool {
    name.as_str()
        .is_none_or(|mime| MimeDatabase::system().is_subclass(mime, EXECUTABLE))
}

#[cfg(test)]
#[path = "programs_tests.rs"]
mod tests;
