//! 编辑 Markdown 的窗口，状态机这一边：谁能改、要开哪几个、还开着几个。文章本身归外壳（`tondo_main/article_window.rs`）。
//!
//! 只为改一篇启动的（`bennu --edit`）没有主窗口，也不起它要的那些（搜索服务、侧栏、目录）：等有人要主窗口再起。

use std::path::{Path, PathBuf};

use file_core::mime::{MimeDatabase, TEXT_MARKDOWN};

use super::application_shutdown::ApplicationShutdownPhase;
use super::FileBrowser;
use crate::commands::publish_desktop_notification_command;
use crate::model::{Message, StartupEnvironment};
use crate::task::{Task, UiTask};
use crate::ui_request::UiRequest;

impl FileBrowser {
    /// 菜单「编辑 Markdown」的出现条件。网盘上的不行，和预览里一样。
    pub(in crate::app) fn is_editable_article(&self, path: &Path) -> bool {
        self.is_the_only_file_chosen(path)
            && !self.selection_traits().some_on_network
            && is_markdown_name(path)
    }

    pub(super) fn edit_articles(
        &mut self,
        paths: Vec<PathBuf>,
        token: Option<String>,
    ) -> Task<Message> {
        self.articles_open += paths.len();
        Task::ui(UiRequest::EditArticles { paths, token })
    }

    /// 只为改一篇启动的：读到的设置里只拿界面怎么画，别的等要主窗口时重新读。
    pub(super) fn accept_settings_without_main_window(
        &mut self,
        settings: StartupEnvironment,
    ) -> Task<Message> {
        if !matches!(
            self.application_shutdown_phase,
            ApplicationShutdownPhase::NotOpened
        ) {
            return Task::none();
        }
        self.system_language = settings.system_language;
        self.user_config = settings.user_config;
        self.refresh_current_language();
        self.sync_window_icons();
        Task::none()
    }

    /// 没有主窗口能写错误：发桌面通知，发出去以后才算少了一个（少到没有就退出了）。
    pub(super) fn report_article_refused_without_main_window(
        &mut self,
        path: &Path,
        reason: String,
    ) -> Task<Message> {
        publish_desktop_notification_command(file_name(path), reason)
            .chain(Task::done(Message::ArticleClosed))
    }
}

pub(super) fn article_refusal(path: &Path, reason: &str) -> String {
    format!("{}: {reason}", file_name(path))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn is_markdown_name(path: &Path) -> bool {
    let types = MimeDatabase::system();
    file_core::mime::type_for_name_only(&types, path)
        .is_some_and(|name| types.is_subclass(&name, TEXT_MARKDOWN))
}
