//! 任务栏、程序坞里 Bennu 图标上的进度条：往会话总线上广播 `com.canonical.Unity.LauncherEntry` 的 `Update`，
//! 画不画由桌面定，没有任务栏的桌面没人听。

use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

use tokio::sync::watch;
use zbus::zvariant::Value;

/// 半秒内做完的活不上任务栏：一闪而过没人看得清，也省得为它连一次总线。
const APPEARS_AFTER: Duration = Duration::from_millis(500);
/// 桌面按桌面文件名认是哪个图标。
const APP_URI: &str = "application://bennu.desktop";
const OBJECT_PATH: &str = "/io/github/nsjsv/Bennu/LauncherEntry";
const INTERFACE: &str = "com.canonical.Unity.LauncherEntry";

/// 图标上现在该显示的进度，百分之几；没有就是不显示。
#[derive(Debug)]
pub struct LauncherProgress {
    percent: watch::Sender<Option<u8>>,
}

impl Default for LauncherProgress {
    fn default() -> Self {
        Self {
            percent: watch::Sender::new(None),
        }
    }
}

impl LauncherProgress {
    /// 一直跟着广播，直到 `self` 没了。总线只在有活要显示时连着：桌面看连接断了就把图标上的收掉，程序崩了也不会
    /// 留下半截进度条。
    pub fn publish(&self) -> impl Future<Output = zbus::Result<()>> + Send + 'static {
        publish(self.percent.subscribe())
    }

    /// `fraction` 是 0 到 1。不到百分之一的变化桌面也画不出来，不往外说。
    pub fn show(&self, fraction: Option<f32>) {
        let percent = fraction.map(|fraction| (fraction * 100.0).round() as u8);
        self.percent
            .send_if_modified(|shown| std::mem::replace(shown, percent) != percent);
    }
}

async fn publish(mut percent: watch::Receiver<Option<u8>>) -> zbus::Result<()> {
    while percent.wait_for(Option::is_some).await.is_ok() {
        tokio::time::sleep(APPEARS_AFTER).await;
        if percent.borrow().is_none() {
            continue;
        }
        let connection = zbus::Connection::session().await?;
        loop {
            let shown = *percent.borrow_and_update();
            announce(&connection, shown).await?;
            if shown.is_none() || percent.changed().await.is_err() {
                break;
            }
        }
    }
    Ok(())
}

async fn announce(connection: &zbus::Connection, percent: Option<u8>) -> zbus::Result<()> {
    let mut properties = HashMap::from([("progress-visible", Value::from(percent.is_some()))]);
    if let Some(percent) = percent {
        properties.insert("progress", Value::from(f64::from(percent) / 100.0));
    }
    connection
        .emit_signal(
            None::<&str>,
            OBJECT_PATH,
            INTERFACE,
            "Update",
            &(APP_URI, properties),
        )
        .await
}
