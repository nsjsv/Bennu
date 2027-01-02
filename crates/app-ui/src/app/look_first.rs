//! 点了一个从别处记下来的路径（搜索结果、收到过的文件）：先看它还在不在，再打开。在后台看：断着的网络盘要等到连上
//! 才答，在界面线程上看，窗口就定住了。

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use bennu_localization::tr;

use super::FileBrowser;
use crate::model::{Message, NavigationMode, SearchWorkspaceSessionId};
use crate::task::Task;

/// 看它是要做什么。搜索结果带着是哪次搜索：等的时候走开了、另搜了，迟来的回信不算。
#[derive(Debug, Clone)]
pub(crate) enum LookPurpose {
    OpenResult(SearchWorkspaceSessionId),
    ShowResultIn {
        folder: PathBuf,
        search: SearchWorkspaceSessionId,
    },
    ShowReceived,
}

/// 看过了：`gone` 是要找的已经不在了。
#[derive(Debug, Clone)]
pub(crate) struct LookedAt {
    path: PathBuf,
    purpose: LookPurpose,
    gone: bool,
}

pub(super) fn look_first(path: PathBuf, purpose: LookPurpose) -> Task<Message> {
    Task::perform(
        async move {
            let looked_for = match &purpose {
                LookPurpose::OpenResult(_) | LookPurpose::ShowReceived => &path,
                // 文件没了，它原来在的文件夹照样打得开。
                LookPurpose::ShowResultIn { folder, .. } => folder,
            };
            let gone = is_gone(looked_for).await;
            LookedAt {
                path,
                purpose,
                gone,
            }
        },
        Message::LookedAt,
    )
}

/// 别的错（不让看、连不上）不算没了，打开的时候会说是怎么回事。
async fn is_gone(path: &Path) -> bool {
    tokio::fs::symlink_metadata(path)
        .await
        .is_err_and(|error| matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory))
}

impl FileBrowser {
    pub(super) fn accept_look(&mut self, looked: LookedAt) -> Task<Message> {
        let LookedAt {
            path,
            purpose,
            gone,
        } = looked;
        let searching = self.active_search().map(|search| search.session_id());
        match purpose {
            LookPurpose::OpenResult(search) | LookPurpose::ShowResultIn { search, .. }
                if searching != Some(search) =>
            {
                Task::none()
            }
            LookPurpose::OpenResult(_) if gone => self.drop_missing_search_result(&path),
            LookPurpose::OpenResult(_) => self.activate_listed_path(path),
            LookPurpose::ShowResultIn { folder, .. } if gone => {
                self.fail_active_search(tr!(
                    "Containing directory is unavailable: %1",
                    folder.display()
                ));
                Task::none()
            }
            LookPurpose::ShowResultIn { folder, .. } => self.show_in_folder(folder, path),
            LookPurpose::ShowReceived if gone => {
                self.show_global_error(tr!("The file is no longer there: %1", path.display()));
                Task::none()
            }
            LookPurpose::ShowReceived => self.show_received_file(path),
        }
    }

    pub(super) fn show_in_folder(&mut self, folder: PathBuf, path: PathBuf) -> Task<Message> {
        let named = Some(path.clone());
        let navigation = self.navigate_toward(folder, NavigationMode::RecordHistory, named);
        let selected = self.reveal_and_select(path);
        Task::batch([navigation, selected, self.request_browser_session_save()])
    }
}
