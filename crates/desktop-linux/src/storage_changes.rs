use std::time::Duration;

use futures_util::stream::{self, BoxStream, Stream, StreamExt};
use gio::glib::{MainContext, SignalHandlerId};
use gio::prelude::ObjectExt;
use tokio::sync::mpsc::{self, UnboundedSender};
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, MessageStream};

use crate::gio_runtime::{
    run_on_gio_thread, run_with_volume_monitor, wait_for_volume_monitor_refresh_deferred,
};

/// 一次插入或挂载会连发十几个信号；安静这么久才算一次变化。
const CHANGE_SETTLE: Duration = Duration::from_millis(200);
const VOLUME_MONITOR_SIGNALS: [&str; 9] = [
    "volume-added",
    "volume-removed",
    "volume-changed",
    "mount-added",
    "mount-removed",
    "mount-changed",
    "drive-connected",
    "drive-disconnected",
    "drive-changed",
];
const MOUNT_TABLE_SIGNALS: [&str; 2] = ["mounts-changed", "mountpoints-changed"];

/// 设备与挂载（含网络位置）有变化时发一个 `()`，一阵变化只发一次。
///
/// 三路来源彼此独立：挂载表监控（`/proc/self/mountinfo` 与 `fstab`）在 `bennu-gio` 上立刻连好，
/// 不必等 `gio::VolumeMonitor`；`VolumeMonitor` 覆盖 gvfs 的卷（含网络位置）但在专属线程延迟
/// 就绪；UDisks2 覆盖未挂载的块设备。任一路连不上只记一条警告，其余照常工作。
pub fn storage_changes() -> impl Stream<Item = ()> + Send + 'static {
    let gio = stream::select(mount_table_changes(), gio_volume_changes());
    let changes = stream::select(gio, udisks_changes());
    stream::unfold(changes, |mut changes| async move {
        changes.next().await?;
        while let Ok(Some(())) = tokio::time::timeout(CHANGE_SETTLE, changes.next()).await {}
        Some(((), changes))
    })
}

fn mount_table_changes() -> BoxStream<'static, ()> {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let connected = run_on_gio_thread(move || async move {
        // GIO 对象只能在所属线程上用：信号在这里连，也要在这里断，
        // 所以挂一个本地任务等到流被丢弃（发送端关闭）再断开。
        let table = gio_unix::MountMonitor::get();
        let table_signals = connect_changes(&table, &MOUNT_TABLE_SIGNALS, &sender);
        MainContext::ref_thread_default().spawn_local(async move {
            sender.closed().await;
            for signal in table_signals {
                table.disconnect(signal);
            }
        });
    });
    stream::once(connected)
        .filter_map(|connected| async move {
            if let Err(error) = connected {
                tracing::warn!(%error, "mount table changes from GIO are unavailable");
            }
            None::<()>
        })
        .chain(stream::poll_fn(move |context| receiver.poll_recv(context)))
        .boxed()
}

fn gio_volume_changes() -> BoxStream<'static, ()> {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let connected = run_with_volume_monitor(move |monitor| async move {
        // VolumeMonitor 对象只能在 bennu-gio-volumes 线程上用：信号在这里连，也要在这里断。
        let volume_signals = connect_changes(&monitor, &VOLUME_MONITOR_SIGNALS, &sender);
        MainContext::ref_thread_default().spawn_local(async move {
            // 若冷启动期间设备枚举因等待初始化超时，补发一次刷新让便携设备出现并清除超时提示；
            // 用 biased 保证流已关闭时不消费标记，且最多补刷一次，避免真正超时时反复重试。
            tokio::select! {
                biased;
                _ = sender.closed() => {}
                _ = wait_for_volume_monitor_refresh_deferred() => {
                    let _ = sender.send(());
                    sender.closed().await;
                }
            }
            for signal in volume_signals {
                monitor.disconnect(signal);
            }
        });
    });
    stream::once(connected)
        .filter_map(|connected| async move {
            if let Err(error) = connected {
                tracing::warn!(%error, "storage changes from GIO are unavailable");
            }
            None::<()>
        })
        .chain(stream::poll_fn(move |context| receiver.poll_recv(context)))
        .boxed()
}

fn connect_changes(
    monitor: &impl ObjectExt,
    signals: &[&str],
    sender: &UnboundedSender<()>,
) -> Vec<SignalHandlerId> {
    signals
        .iter()
        .map(|signal| {
            let sender = sender.clone();
            monitor.connect_local(signal, false, move |_| {
                let _ = sender.send(());
                None
            })
        })
        .collect()
}

fn udisks_changes() -> BoxStream<'static, ()> {
    stream::once(udisks_signal_stream())
        .flat_map(|signals| match signals {
            Ok(signals) => signals.map(|_| ()).boxed(),
            Err(error) => {
                tracing::warn!(%error, "storage changes from UDisks2 are unavailable");
                stream::empty().boxed()
            }
        })
        .boxed()
}

async fn udisks_signal_stream() -> zbus::Result<MessageStream> {
    let connection = Connection::system().await?;
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.UDisks2")?
        .path_namespace("/org/freedesktop/UDisks2")?
        .build();
    MessageStream::for_match_rule(rule, &connection, None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_table_and_fstab_changes_reach_the_storage_stream_without_a_volume() {
        MainContext::new()
            .with_thread_default(|| {
                let table = gio_unix::MountMonitor::get();
                let (sender, mut receiver) = mpsc::unbounded_channel();
                let signals = connect_changes(&table, &MOUNT_TABLE_SIGNALS, &sender);
                for signal in ["mounts-changed", "mountpoints-changed"] {
                    table.emit_by_name::<()>(signal, &[]);
                    receiver.try_recv().unwrap();
                }
                for signal in signals {
                    table.disconnect(signal);
                }
            })
            .unwrap();
    }
}
