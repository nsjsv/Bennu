//! 打开文章里的链接：网址、邮件地址交给默认的程序；本机的只在文件管理器里找给人看，不替文章打开它（一点就跑的程序不该藏在
//! 一篇文章里）。

use bennu_preview::article_links::LinkTarget;
use bennu_tondo::launch_errors::url_open_error_text;
use desktop_linux::{open_url, DesktopActivationEvent, DesktopStartupId, LocalWorkspaceRequest};

/// 通到本机的，交回要主窗口去的地方。
pub(crate) async fn open_article_link(
    target: LinkTarget,
    activation_token: Option<String>,
) -> Result<Option<DesktopActivationEvent>, String> {
    let place = match target {
        LinkTarget::Address(address) => {
            let opened = open_url(&address, activation_token.as_deref()).await;
            return opened
                .map(|()| None)
                .map_err(|error| url_open_error_text(&error));
        }
        LinkTarget::File(place) | LinkTarget::Folder(place) => place,
    };
    let look = tokio::task::spawn_blocking(|| LocalWorkspaceRequest::from_cli_paths(vec![place]));
    let workspace = look.await.map_err(|error| error.to_string())?;
    let workspace = workspace.map_err(|error| error.to_string())?;
    let startup = DesktopStartupId::none();
    Ok(Some(DesktopActivationEvent::MergeWorkspace(
        workspace, startup,
    )))
}
