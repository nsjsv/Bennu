//! 桌面自己的搜索框里搜得到 Bennu 索引的文件：会话总线上的一个小服务，桌面来问才由总线启动，一阵没人问就退出。
//! 两家桌面各有一套接口（[`runner`]、[`shell_provider`]），找和打开是同一套（[`index`]、[`opening`]）。

mod index;
mod opening;
mod runner;
mod shell_provider;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use desktop_linux::TerminalChoice;
use tokio::sync::Notify;

use index::Index;
use opening::Opening;

pub const BUS_NAME: &str = "io.github.nsjsv.Bennu.Search";
pub const OBJECT_PATH: &str = "/io/github/nsjsv/Bennu/Search";

/// 打字时一个字母问一次，两次搜索之间也常隔几十秒；再久就是用完了，不留着占内存。
const LEAVES_AFTER: Duration = Duration::from_secs(60);

/// 桌面叫了一次：退出的时间从头算。
#[derive(Clone, Default)]
struct Asked(Arc<Notify>);

impl Asked {
    fn now(&self) {
        self.0.notify_one();
    }

    async fn quiet_for(&self, time: Duration) {
        while tokio::time::timeout(time, self.0.notified()).await.is_ok() {}
    }
}

/// 一直跑到没人问为止。`terminal` 是用户选的终端：默认程序是命令行的（编辑器）在它里面开。
pub fn run(terminal: TerminalChoice) -> zbus::Result<()> {
    bennu_localization::set_current_language(bennu_localization::detect_system_language());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(serve(terminal, LEAVES_AFTER))
}

async fn serve(terminal: TerminalChoice, leaves_after: Duration) -> zbus::Result<()> {
    let asked = Asked::default();
    let index = Arc::new(Index::default());
    let connection = zbus::connection::Builder::session()?.build().await?;
    let opening = Arc::new(Opening::new(connection.clone(), terminal));
    // 对象放好了才占名字：总线一占上就把排着的请求送来。
    let server = connection.object_server();
    let runner = runner::Runner::new(asked.clone(), Arc::clone(&index), Arc::clone(&opening));
    server.at(OBJECT_PATH, runner).await?;
    let provider = shell_provider::ShellProvider::new(asked.clone(), index, opening);
    server.at(OBJECT_PATH, provider).await?;
    connection.request_name(BUS_NAME).await?;
    asked.quiet_for(leaves_after).await;
    connection.release_name(BUS_NAME).await?;
    // 不等它自己收尾：放在总线上的对象手里也有这条连接，等不到。
    connection.close().await
}

/// 结果底下那行小字：在哪个文件夹里，主目录写成 `~`。
fn folder_text(path: &Path) -> String {
    let folder = path.parent().unwrap_or(path);
    match folder.strip_prefix(file_core::app_dirs::home_dir()) {
        Ok(inside) if inside.as_os_str().is_empty() => "~".to_owned(),
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => folder.display().to_string(),
    }
}

/// 桌面会把它写进自己的日志。
fn failed(error: file_search::SearchError) -> zbus::fdo::Error {
    zbus::fdo::Error::Failed(error.to_string())
}

#[cfg(test)]
mod service_tests;
