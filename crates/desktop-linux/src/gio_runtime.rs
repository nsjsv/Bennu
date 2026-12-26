//! 所有 GIO 操作共用的常驻线程。GIO 对象只能在拥有它的线程与 thread-default
//! `MainContext` 上使用；进程级 `VolumeMonitor` 要由一直在跑的主循环驱动，设备拔出等信号
//! 才会继续更新（见 gvfs-device-guidelines）。调用方的闭包在该线程上构造 future，作为主循环
//! 上的本地任务执行，彼此不阻塞——一个慢的网络挂载不会挡住设备刷新。跨线程只返回纯 Rust 值。
//!
//! `gio::VolumeMonitor::get()` 首次调用会经 D-Bus 同步激活远端监控服务（如
//! `gvfs-udisks2-volume-monitor`），在冷启动或有慢挂载时可能阻塞数十秒。因此把它单独放到
//! `bennu-gio-volumes` 线程里延迟初始化：启动线程本身不等待 `get()` 返回，既不会挡住
//! `AppInfo`/终端/文件操作共用的 `bennu-gio` 线程，也不会把 Tokio 工作线程锁在 `LazyLock` 里。

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::Duration;

use futures_util::stream::{self, Stream, StreamExt};
use gio::glib::MainContext;
use gio::prelude::{FileExt, FileMonitorExt};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot, Notify};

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

type GioJob = Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = ()>>> + Send>;
type MonitorJob<M> = Box<dyn FnOnce(M) -> Pin<Box<dyn Future<Output = ()>>> + Send>;

struct GioRuntime {
    job_sender: mpsc::UnboundedSender<GioJob>,
}

struct VolumeMonitorWorker<M> {
    job_sender: mpsc::UnboundedSender<MonitorJob<M>>,
    ready: Arc<AtomicBool>,
}

struct VolumeMonitorRefreshGate {
    deferred: AtomicBool,
    notify: Notify,
}

impl VolumeMonitorRefreshGate {
    const fn new() -> Self {
        Self {
            deferred: AtomicBool::new(false),
            notify: Notify::const_new(),
        }
    }

    fn mark_deferred(&self) {
        self.deferred.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    fn take_deferred(&self) -> bool {
        self.deferred.swap(false, Ordering::AcqRel)
    }

    async fn wait_for_deferred(&self) {
        loop {
            let mut notified = std::pin::pin!(self.notify.notified());
            notified.as_mut().enable();
            if self.take_deferred() {
                return;
            }
            notified.await;
        }
    }
}

static GIO_RUNTIME: LazyLock<Result<GioRuntime, Arc<GioRuntimeStartError>>> =
    LazyLock::new(|| GioRuntime::start().map_err(Arc::new));

static VOLUME_MONITOR_RUNTIME: LazyLock<
    Result<VolumeMonitorWorker<gio::VolumeMonitor>, Arc<GioRuntimeStartError>>,
> = LazyLock::new(|| {
    VolumeMonitorWorker::start_with("bennu-gio-volumes", gio::VolumeMonitor::get).map_err(Arc::new)
});

/// `load_storage_devices()` 等 `VolumeMonitor` 初始化超时时置位；等监控线程连好信号后消费，
/// 触发一次设备列表补刷，让便携设备在后台就绪后自动出现并清除临时超时提示。
static VOLUME_MONITOR_REFRESH: VolumeMonitorRefreshGate = VolumeMonitorRefreshGate::new();

pub(crate) fn volume_monitor_is_ready() -> bool {
    VOLUME_MONITOR_RUNTIME
        .as_ref()
        .is_ok_and(VolumeMonitorWorker::is_ready)
}

pub(crate) fn mark_volume_monitor_refresh_deferred() {
    VOLUME_MONITOR_REFRESH.mark_deferred();
}

pub(crate) async fn wait_for_volume_monitor_refresh_deferred() {
    VOLUME_MONITOR_REFRESH.wait_for_deferred().await;
}

impl GioRuntime {
    fn start() -> Result<Self, GioRuntimeStartError> {
        let (job_sender, mut job_receiver) = mpsc::unbounded_channel::<GioJob>();
        thread::Builder::new()
            .name("bennu-gio".to_owned())
            .spawn(move || {
                let context = MainContext::new();
                let spawner = context.clone();
                context.block_on(async move {
                    while let Some(job) = job_receiver.recv().await {
                        spawner.spawn_local(job());
                    }
                });
            })
            .map_err(GioRuntimeStartError::Thread)?;
        Ok(Self { job_sender })
    }
}

impl<M: Clone + 'static> VolumeMonitorWorker<M> {
    /// 立刻返回，不等 `init()` 完成；真正的阻塞初始化只在专属后台线程上跑一次。
    fn start_with(
        name: &str,
        init: impl FnOnce() -> M + Send + 'static,
    ) -> Result<Self, GioRuntimeStartError> {
        let (job_sender, mut job_receiver) = mpsc::unbounded_channel::<MonitorJob<M>>();
        let ready = Arc::new(AtomicBool::new(false));
        let worker_ready = Arc::clone(&ready);
        thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let context = MainContext::new();
                let spawner = context.clone();
                context.block_on(async move {
                    let monitor = init();
                    worker_ready.store(true, Ordering::Release);
                    while let Some(job) = job_receiver.recv().await {
                        spawner.spawn_local(job(monitor.clone()));
                    }
                });
            })
            .map_err(GioRuntimeStartError::Thread)?;
        Ok(Self { job_sender, ready })
    }

    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    async fn run<T, Job, Work>(&self, job: Job) -> Result<T, GioRuntimeError>
    where
        T: Send + 'static,
        Job: FnOnce(M) -> Work + Send + 'static,
        Work: Future<Output = T> + 'static,
    {
        let (response_sender, response_receiver) = oneshot::channel();
        let job: MonitorJob<M> = Box::new(move |monitor| {
            Box::pin(async move {
                // 调用方在 init 完成前已经超时或取消时直接跳过，避免白做一次查询。
                if response_sender.is_closed() {
                    return;
                }
                let _ = response_sender.send(job(monitor).await);
            })
        });
        self.job_sender
            .send(job)
            .map_err(|_| GioRuntimeError::Stopped)?;
        response_receiver
            .await
            .map_err(|_| GioRuntimeError::Stopped)
    }
}

/// 在普通 GIO 线程上执行 `job` 构造的 future，不触碰 `VolumeMonitor`。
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
            if response_sender.is_closed() {
                return;
            }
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

/// 在专属 `VolumeMonitor` 线程上执行 `job` 构造的 future，避免慢初始化阻塞普通 GIO 请求。
pub(crate) async fn run_with_volume_monitor<T, Job, Work>(job: Job) -> Result<T, GioRuntimeError>
where
    T: Send + 'static,
    Job: FnOnce(gio::VolumeMonitor) -> Work + Send + 'static,
    Work: Future<Output = T> + 'static,
{
    let runtime = match &*VOLUME_MONITOR_RUNTIME {
        Ok(runtime) => runtime,
        Err(source) => return Err(GioRuntimeError::Start(source.clone())),
    };
    runtime.run(job).await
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
                    MainContext::thread_default().is_some(),
                )
            })
        };
        let first = probe().await.unwrap();
        let second = probe().await.unwrap();

        assert!(first.1 && second.1);
        assert_eq!(first.0, second.0);
        assert_ne!(first.0, thread::current().id());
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

    #[tokio::test]
    async fn slow_volume_monitor_init_does_not_block_general_gio_or_tokio() {
        let (release_sender, release_receiver) = std::sync::mpsc::sync_channel::<()>(1);
        let worker = VolumeMonitorWorker::start_with("test-slow-vm", move || {
            release_receiver.recv().unwrap();
            42u32
        })
        .unwrap();

        assert!(!worker.is_ready(), "worker must not report ready before init finishes");

        let timed_out_ran = Arc::new(AtomicBool::new(false));
        let timed_out_ran_flag = Arc::clone(&timed_out_ran);
        let first = tokio::time::timeout(
            Duration::from_millis(50),
            worker.run(move |_| async move {
                timed_out_ran_flag.store(true, Ordering::SeqCst);
            }),
        )
        .await;
        assert!(first.is_err(), "first call should time out during init");

        let general = tokio::time::timeout(
            Duration::from_millis(500),
            run_on_gio_thread(|| async { "ok" }),
        )
        .await
        .expect("general GIO thread must not wait for volume monitor init")
        .unwrap();
        assert_eq!(general, "ok");

        let second = tokio::spawn(async move {
            let value = worker
                .run(|value| async move { value })
                .await
                .unwrap();
            (value, worker.is_ready())
        });
        release_sender.send(()).unwrap();
        let (value, ready) = second.await.unwrap();
        assert_eq!(value, 42);
        assert!(ready, "worker should report ready once init finishes");
        assert!(
            !timed_out_ran.load(Ordering::SeqCst),
            "timed-out job should be skipped once init completes"
        );
    }

    #[tokio::test]
    async fn refresh_gate_wakes_both_before_and_after_waiting() {
        let gate = Arc::new(VolumeMonitorRefreshGate::new());

        gate.mark_deferred();
        tokio::time::timeout(Duration::from_millis(100), gate.wait_for_deferred())
            .await
            .expect("already-deferred refresh should wake immediately");
        assert!(!gate.take_deferred(), "refresh flag should be consumed once");

        let waiter_gate = Arc::clone(&gate);
        let waiter = tokio::spawn(async move {
            waiter_gate.wait_for_deferred().await;
        });
        tokio::task::yield_now().await;
        gate.mark_deferred();
        tokio::time::timeout(Duration::from_millis(100), waiter)
            .await
            .expect("late timeout after signal setup should still wake waiter")
            .unwrap();
    }
}
