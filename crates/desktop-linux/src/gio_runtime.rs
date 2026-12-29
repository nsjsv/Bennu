//! 所有 GIO 操作共用的一个常驻线程，跑的是 GLib 的全局默认主循环，进程里没有别人跑它。GIO 对象只能在拥有它的线程与
//! 它的 `MainContext` 上使用；进程级 `VolumeMonitor` 要由一直在跑的主循环驱动，设备拔出等信号
//! 才会继续更新（见 gvfs-device-guidelines）。调用方的闭包在该线程上构造 future，作为主循环
//! 上的本地任务执行，彼此不阻塞——一个慢的网络挂载不会挡住设备刷新。跨线程只返回纯 Rust 值。
//!
//! 监视器要靠系统的几个监视服务（硬盘、手机、相机各一个），刚开机、挂着很慢的网盘时它们几十秒才回话。要用监视器的
//! 自己等（[`volume_monitor`]），打开文件这些不受影响。

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::Duration;

use futures_util::future::join_all;
use futures_util::stream::{self, Stream, StreamExt};
use gio::glib::{self, MainContext};
use gio::prelude::{FileExt, FileMonitorExt};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot, SetOnce};

/// 一次变化（发现一台电脑、写一个文件）GVfs 连着报好几次；安静这么久才算一次。
const DIRECTORY_CHANGE_SETTLE: Duration = Duration::from_millis(300);

#[derive(Debug, Error)]
pub enum GioRuntimeError {
    #[error("could not start the GIO runtime: {0}")]
    Start(#[source] Arc<io::Error>),
    #[error("the GIO runtime stopped before replying")]
    Stopped,
}

type GioJob = Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = ()>>> + Send>;

struct GioRuntime {
    job_sender: mpsc::UnboundedSender<GioJob>,
}

static GIO_RUNTIME: LazyLock<Result<GioRuntime, Arc<io::Error>>> =
    LazyLock::new(|| GioRuntime::start().map_err(Arc::new));

static VOLUME_MONITOR_IS_UP: SetOnce<()> = SetOnce::const_new();

impl GioRuntime {
    fn start() -> io::Result<Self> {
        let (job_sender, mut job_receiver) = mpsc::unbounded_channel::<GioJob>();
        thread::Builder::new()
            .name("bennu-gio".to_owned())
            .spawn(move || {
                // 手机、相机插拔时 GVfs 把「变了」放进全局默认的主循环里报，不管监视器是在哪个线程建的：自己另建一个的话，
                // 名单更新了却没人知道，要重开程序才看得见。
                let context = MainContext::default();
                let spawner = context.clone();
                context.block_on(async move {
                    spawner.spawn_local(start_volume_monitor());
                    while let Some(job) = job_receiver.recv().await {
                        spawner.spawn_local(job());
                    }
                });
            })?;
        Ok(Self { job_sender })
    }
}

/// 在 GIO 线程上执行 `job` 构造的 future，等它的结果。
pub(crate) async fn run_on_gio_thread<T, Job, Work>(job: Job) -> Result<T, GioRuntimeError>
where
    T: Send + 'static,
    Job: FnOnce() -> Work + Send + 'static,
    Work: Future<Output = T> + 'static,
{
    let runtime = match &*GIO_RUNTIME {
        Ok(runtime) => runtime,
        Err(source) => return Err(GioRuntimeError::Start(source.clone())),
    };
    let (response_sender, response_receiver) = oneshot::channel();
    let job: GioJob = Box::new(move || {
        Box::pin(async move {
            let _ = response_sender.send(job().await);
        })
    });
    runtime
        .job_sender
        .send(job)
        .map_err(|_| GioRuntimeError::Stopped)?;
    response_receiver
        .await
        .map_err(|_| GioRuntimeError::Stopped)
}

/// 服务没回话就去拿监视器，GIO 会拿着一把全进程的锁在里面干等，那时别的线程连列程序、建 `GFile` 都得等这把锁，挪到
/// 另一个线程上也没用。所以先叫醒它们、等都回了话再拿，那时一下就好。
async fn start_volume_monitor() {
    if let Err(error) = volume_services_answer().await {
        tracing::warn!(%error, "volume services cannot be asked");
    }
    // 进程里只有一个，没人拿着就没了：留住这一份，之后拿到的还是它。
    std::mem::forget(gio::VolumeMonitor::get());
    VOLUME_MONITOR_IS_UP.set(()).expect("只在这里起一次");
}

async fn volume_services_answer() -> Result<(), glib::Error> {
    let bus = gio::bus_get_future(gio::BusType::Session).await?;
    // 进程里 GIO 用的都是这一条，它默认总线一断就把程序杀掉，正在复制的也跟着断。
    bus.set_exit_on_close(false);
    let ask = |service: String, path, interface, method| {
        let bus = bus.clone();
        async move {
            let flags = gio::DBusCallFlags::NONE;
            // 多久都等：它们本来就慢，起不来时总线会说。
            let patience = i32::MAX;
            bus.call_future(
                Some(&service),
                path,
                interface,
                method,
                None,
                None,
                flags,
                patience,
            )
            .await
        }
    };
    let bus_name = "org.freedesktop.DBus".to_owned();
    let (services,) = ask(
        bus_name,
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListActivatableNames",
    )
    .await?
    .get::<(Vec<String>,)>()
    .expect("总线回的是名字的列表");
    let volume_services = services
        .into_iter()
        .filter(|name| name.starts_with("org.gtk.vfs.") && name.ends_with("VolumeMonitor"))
        .map(|name| {
            ask(
                name,
                "/org/gtk/Private/RemoteVolumeMonitor",
                "org.gtk.Private.RemoteVolumeMonitor",
                "IsSupported",
            )
        });
    // 只等回话，回的是什么由监视器自己再问；起不来的也算回了，问它时马上就知道。
    join_all(volume_services).await;
    Ok(())
}

/// 设备监视器，没起来就等。只在 GIO 线程上用。
pub(crate) async fn volume_monitor() -> gio::VolumeMonitor {
    VOLUME_MONITOR_IS_UP.wait().await;
    gio::VolumeMonitor::get()
}

/// 设备监视器，还没起来是 `None`。只在 GIO 线程上用。
pub(crate) fn volume_monitor_if_up() -> Option<gio::VolumeMonitor> {
    VOLUME_MONITOR_IS_UP
        .get()
        .map(|()| gio::VolumeMonitor::get())
}

/// GVfs 报 `uri` 这个目录里有变化时发一个 `()`，一阵变化只发一次。监视接上之前的变化看不到，
/// 所以接上后先发一个；目录不支持监视（比如电脑的共享列表）时什么也不发。
pub(crate) fn gio_directory_changes(uri: String) -> impl Stream<Item = ()> + Send + 'static {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let connected = run_on_gio_thread(move || async move {
        let monitor = match gio::File::for_uri(&uri)
            .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            Ok(monitor) => monitor,
            Err(error) => {
                tracing::debug!(%error, uri, "directory is not watched");
                return;
            }
        };
        let changed = sender.clone();
        monitor.connect_changed(move |_, _, _, _| {
            let _ = changed.send(());
        });
        let _ = sender.send(());
        // 监视器只能在 GIO 线程上用：留在这里，等流被丢弃（接收端关闭）再取消。
        MainContext::ref_thread_default().spawn_local(async move {
            sender.closed().await;
            monitor.cancel();
        });
    });
    let changes = stream::once(connected)
        .filter_map(|_| async { None::<()> })
        .chain(stream::poll_fn(move |context| receiver.poll_recv(context)))
        .boxed();
    stream::unfold(changes, |mut changes| async move {
        changes.next().await?;
        while let Ok(Some(())) = tokio::time::timeout(DIRECTORY_CHANGE_SETTLE, changes.next()).await
        {
        }
        Some(((), changes))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn gio_requests_reuse_one_thread_default_context() {
        let probe = || {
            run_on_gio_thread(|| async {
                (
                    thread::current().id(),
                    MainContext::ref_thread_default().is_owner(),
                )
            })
        };
        let first = probe().await.unwrap();
        let second = probe().await.unwrap();

        assert!(first.1 && second.1);
        assert_eq!(first.0, second.0);
        assert_ne!(first.0, thread::current().id());
    }

    /// 手机插拔是 GVfs 放在这里报的，没人跑它就永远收不到。
    #[tokio::test]
    async fn what_is_put_on_the_default_main_loop_runs_on_the_gio_thread() {
        let gio_thread = run_on_gio_thread(|| async { thread::current().id() });
        let gio_thread = gio_thread.await.unwrap();
        let (sender, receiver) = oneshot::channel();
        glib::idle_add_once(move || {
            let _ = sender.send(thread::current().id());
        });

        let ran_on = tokio::time::timeout(Duration::from_secs(5), receiver).await;

        assert_eq!(ran_on.expect("没有人跑它").unwrap(), gio_thread);
    }

    #[tokio::test]
    async fn a_pending_request_does_not_block_later_requests() {
        let (started_sender, started_receiver) = oneshot::channel();
        let (release_sender, release_receiver) = oneshot::channel::<()>();
        let first = tokio::spawn(run_on_gio_thread(move || async move {
            let _ = started_sender.send(());
            let _ = release_receiver.await;
            "first"
        }));
        started_receiver.await.unwrap();

        let second = run_on_gio_thread(|| async { "second" }).await.unwrap();

        assert_eq!(second, "second");
        release_sender.send(()).unwrap();
        assert_eq!(first.await.unwrap().unwrap(), "first");
    }
}
