//! 所有 GIO 操作共用的一个常驻线程，跑的是 GLib 的全局默认主循环，进程里没有别人跑它。GIO 对象只能在拥有它的线程与
//! 它的 `MainContext` 上使用；进程级 `VolumeMonitor` 要由一直在跑的主循环驱动，设备拔出等信号
//! 才会继续更新（见 gvfs-device-guidelines）。调用方的闭包在该线程上构造 future，作为主循环
//! 上的本地任务执行，彼此不阻塞——一个慢的网络挂载不会挡住设备刷新。跨线程只返回纯 Rust 值。

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::Duration;

use futures_util::stream::{self, Stream, StreamExt};
use gio::glib::MainContext;
use gio::prelude::{FileExt, FileMonitorExt};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};

/// 一次变化（发现一台电脑、写一个文件）GVfs 连着报好几次；安静这么久才算一次。
const DIRECTORY_CHANGE_SETTLE: Duration = Duration::from_millis(300);

#[derive(Debug, Error)]
pub enum GioRuntimeStartError {
    #[error("could not start the GIO thread: {0}")]
    Thread(#[source] io::Error),
    #[error("the GIO thread stopped during initialization")]
    InitializationStopped,
}

#[derive(Debug, Error)]
pub enum GioRuntimeError {
    #[error("could not start the GIO runtime: {0}")]
    Start(#[source] Arc<GioRuntimeStartError>),
    #[error("the GIO runtime stopped before replying")]
    Stopped,
}

type GioJob = Box<dyn FnOnce(gio::VolumeMonitor) -> Pin<Box<dyn Future<Output = ()>>> + Send>;

struct GioRuntime {
    job_sender: mpsc::UnboundedSender<GioJob>,
}

static GIO_RUNTIME: LazyLock<Result<GioRuntime, Arc<GioRuntimeStartError>>> =
    LazyLock::new(|| GioRuntime::start().map_err(Arc::new));

impl GioRuntime {
    fn start() -> Result<Self, GioRuntimeStartError> {
        let (job_sender, mut job_receiver) = mpsc::unbounded_channel::<GioJob>();
        let (startup_sender, startup_receiver) = std::sync::mpsc::sync_channel(1);
        thread::Builder::new()
            .name("bennu-gio".to_owned())
            .spawn(move || {
                // 手机、相机插拔时 GVfs 把「变了」放进全局默认的主循环里报，不管监视器是在哪个线程建的：自己另建一个的话，
                // 名单更新了却没人知道，要重开程序才看得见。
                let context = MainContext::default();
                let spawner = context.clone();
                context.block_on(async move {
                    let monitor = gio::VolumeMonitor::get();
                    if startup_sender.send(()).is_err() {
                        return;
                    }
                    while let Some(job) = job_receiver.recv().await {
                        spawner.spawn_local(job(monitor.clone()));
                    }
                });
            })
            .map_err(GioRuntimeStartError::Thread)?;
        startup_receiver
            .recv()
            .map_err(|_| GioRuntimeStartError::InitializationStopped)?;
        Ok(Self { job_sender })
    }
}

/// 在 GIO 线程上执行 `job` 构造的 future，等它的结果。
pub(crate) async fn run_on_gio_thread<T, Job, Work>(job: Job) -> Result<T, GioRuntimeError>
where
    T: Send + 'static,
    Job: FnOnce(gio::VolumeMonitor) -> Work + Send + 'static,
    Work: Future<Output = T> + 'static,
{
    let runtime = match &*GIO_RUNTIME {
        Ok(runtime) => runtime,
        Err(source) => return Err(GioRuntimeError::Start(source.clone())),
    };
    let (response_sender, response_receiver) = oneshot::channel();
    let job: GioJob = Box::new(move |monitor| {
        Box::pin(async move {
            let _ = response_sender.send(job(monitor).await);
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

/// GVfs 报 `uri` 这个目录里有变化时发一个 `()`，一阵变化只发一次。监视接上之前的变化看不到，
/// 所以接上后先发一个；目录不支持监视（比如电脑的共享列表）时什么也不发。
pub(crate) fn gio_directory_changes(uri: String) -> impl Stream<Item = ()> + Send + 'static {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let connected = run_on_gio_thread(move |_| async move {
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
            run_on_gio_thread(|_| async {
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
        let gio_thread = run_on_gio_thread(|_| async { thread::current().id() });
        let gio_thread = gio_thread.await.unwrap();
        let (sender, receiver) = oneshot::channel();
        gio::glib::idle_add_once(move || {
            let _ = sender.send(thread::current().id());
        });

        let ran_on = tokio::time::timeout(Duration::from_secs(5), receiver).await;

        assert_eq!(ran_on.expect("没有人跑它").unwrap(), gio_thread);
    }

    #[tokio::test]
    async fn a_pending_request_does_not_block_later_requests() {
        let (started_sender, started_receiver) = oneshot::channel();
        let (release_sender, release_receiver) = oneshot::channel::<()>();
        let first = tokio::spawn(run_on_gio_thread(move |_| async move {
            let _ = started_sender.send(());
            let _ = release_receiver.await;
            "first"
        }));
        started_receiver.await.unwrap();

        let second = run_on_gio_thread(|_| async { "second" }).await.unwrap();

        assert_eq!(second, "second");
        release_sender.send(()).unwrap();
        assert_eq!(first.await.unwrap().unwrap(), "first");
    }
}
