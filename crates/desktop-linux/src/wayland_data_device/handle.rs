//! 进程里那条 Wayland 数据设备线程的句柄：剪贴板、主选区、各窗口的拖放都经它。
//!
//! 一个 Wayland 客户端在一个 seat 上只该有一个 `wl_data_device`：有的合成器每个客户端只留一个没聚焦
//! 时建的设备，后建的把先建的顶掉；聚焦以后才建的又收不到当前剪贴板，要等焦点离开再回来。所以整个
//! 进程一条线程、每个 seat 一个设备，在第一个窗口第一次提交之前建好（[`WaylandDataDevice::connect`]
//! 等设备建好才返回），窗口只是挂上去、摘下来。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::calloop::channel::{self, Sender};
use thiserror::Error;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use super::selection::{SelectionContent, SelectionTarget, TEXT_MIME_TYPES};
use super::source_session::{
    WaylandDndCommandError, WaylandFileDragIcon, WaylandFileDragSessionId,
};
use super::{run_worker, WaylandDndEvent};
use crate::dropped_content::DropAcceptance;
use crate::file_dnd_runtime::{spawn_file_dnd_thread, FileDndRuntime};

/// iced 这类同步读文字的界面等剪贴板最多等这么久：对方程序不回时不能把界面也卡住。
const TEXT_READ_TIMEOUT: Duration = Duration::from_secs(1);

static NEXT_WINDOW_KEY: AtomicU64 = AtomicU64::new(1);

/// 每个显示连着的那条线程：同一个显示再连时给同一条（程序只连一个显示，测试里各连各的）。
static CONNECTED: Mutex<Vec<(usize, Weak<Worker>)>> = Mutex::new(Vec::new());

#[derive(Debug, Error)]
pub enum WaylandDataDeviceError {
    #[error("could not start the Wayland data device worker: {source}")]
    ThreadSpawn {
        #[source]
        source: std::io::Error,
    },
    #[error("could not initialize the Wayland data device at {stage}: {details}")]
    Setup {
        stage: &'static str,
        details: String,
    },
    #[error("the Wayland data device worker is not running")]
    WorkerStopped,
    #[error("could not read the {mime} clipboard data: {details}")]
    Read { mime: String, details: String },
}

/// 线程那头读完一种格式交回来的：内容，或读不成的原因。
pub(super) type ReadReply = Box<dyn FnOnce(Result<Vec<u8>, String>) + Send>;

pub(super) enum Command {
    AttachWindow {
        window: WindowKey,
        surface_ptr: usize,
        acceptance: DropAcceptance,
        events: UnboundedSender<WaylandDndEvent>,
        attached: mpsc::SyncSender<Result<(), WaylandDataDeviceError>>,
    },
    DetachWindow {
        window: WindowKey,
        detached: mpsc::SyncSender<()>,
    },
    StartFileDrag {
        window: WindowKey,
        session_id: WaylandFileDragSessionId,
        paths: Vec<PathBuf>,
        icon: WaylandFileDragIcon,
    },
    WriteSelection {
        target: SelectionTarget,
        content: SelectionContent,
    },
    SelectionFormats {
        target: SelectionTarget,
        formats: Box<dyn FnOnce(Vec<String>) + Send>,
    },
    ReadSelection {
        target: SelectionTarget,
        mime: String,
        read: ReadReply,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WindowKey(u64);

impl WindowKey {
    fn unique() -> Self {
        Self(NEXT_WINDOW_KEY.fetch_add(1, Ordering::Relaxed))
    }
}

/// 线程活到最后一个句柄放掉：那时叫它退出、等它退完（见 [`FileDndRuntime`]）。
struct Worker {
    commands: Sender<Command>,
    /// 留着只为放掉时叫线程退出；测试里还要看有没有线程。
    _link: WorkerLink,
}

enum WorkerLink {
    Thread {
        _runtime: FileDndRuntime,
    },
    /// 测试里不起线程：命令留在这里，发得出去、没人处理。
    #[cfg(any(test, feature = "test-support"))]
    Parked {
        _commands: Mutex<channel::Channel<Command>>,
    },
}

/// 这个进程的 Wayland 数据设备。
#[derive(Clone)]
pub struct WaylandDataDevice {
    worker: Arc<Worker>,
}

impl std::fmt::Debug for WaylandDataDevice {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("WaylandDataDevice")
    }
}

impl WaylandDataDevice {
    /// 连上 `display_ptr`（窗口库的 `wl_display`）上的数据设备：已经连着就是那一个，没有就起线程，
    /// 等各 seat 的设备都建好、请求发出去才返回。
    pub fn connect(display_ptr: usize) -> Result<Self, WaylandDataDeviceError> {
        let mut connected = CONNECTED.lock().unwrap_or_else(PoisonError::into_inner);
        connected.retain(|(_, worker)| worker.strong_count() > 0);
        if let Some(worker) = connected
            .iter()
            .find(|(display, _)| *display == display_ptr)
            .and_then(|(_, worker)| worker.upgrade())
        {
            return Ok(Self { worker });
        }
        let (commands, received) = channel::channel();
        let (ready, readiness) = mpsc::sync_channel(1);
        let thread = spawn_file_dnd_thread("wayland-data-device", move |shutdown| {
            run_worker(display_ptr, received, shutdown, ready);
        })
        .map_err(|source| WaylandDataDeviceError::ThreadSpawn { source })?;
        // 建不成时线程已经自己退了；`thread` 随之 drop，等它退完。
        readiness
            .recv()
            .unwrap_or(Err(WaylandDataDeviceError::WorkerStopped))?;
        let worker = Arc::new(Worker {
            commands,
            _link: WorkerLink::Thread { _runtime: thread },
        });
        connected.push((display_ptr, Arc::downgrade(&worker)));
        Ok(Self { worker })
    }

    /// 不带线程：测试只看命令有没有发出去。
    #[cfg(any(test, feature = "test-support"))]
    pub fn without_thread() -> Self {
        let (commands, received) = channel::channel();
        Self {
            worker: Arc::new(Worker {
                commands,
                _link: WorkerLink::Parked {
                    _commands: Mutex::new(received),
                },
            }),
        }
    }

    /// 挂上一个窗口（`surface_ptr` 是它的 `wl_surface`）：拖进这个窗口的东西、从它拖出去的结果发到
    /// `events`。窗口关掉之前要先放掉返回的句柄。
    pub fn attach_window(
        &self,
        surface_ptr: usize,
        acceptance: DropAcceptance,
        events: UnboundedSender<WaylandDndEvent>,
    ) -> Result<WaylandWindowDnd, WaylandDataDeviceError> {
        let window = WindowKey::unique();
        let (attached, attaching) = mpsc::sync_channel(1);
        self.send(Command::AttachWindow {
            window,
            surface_ptr,
            acceptance,
            events,
            attached,
        })?;
        attaching
            .recv()
            .unwrap_or(Err(WaylandDataDeviceError::WorkerStopped))?;
        Ok(WaylandWindowDnd {
            device: self.clone(),
            window,
        })
    }

    /// 把 `content` 放进剪贴板或主选区（用最近一次输入事件的 serial）。
    pub fn write_selection(
        &self,
        target: SelectionTarget,
        content: SelectionContent,
    ) -> Result<(), WaylandDataDeviceError> {
        self.send(Command::WriteSelection { target, content })
    }

    /// 剪贴板或主选区里有哪些格式；空的、没有焦点时是空表。
    pub async fn selection_formats(
        &self,
        target: SelectionTarget,
    ) -> Result<Vec<String>, WaylandDataDeviceError> {
        let (reply, formats) = oneshot::channel();
        self.send(Command::SelectionFormats {
            target,
            formats: Box::new(move |formats| {
                let _ = reply.send(formats);
            }),
        })?;
        formats
            .await
            .map_err(|_| WaylandDataDeviceError::WorkerStopped)
    }

    /// 读剪贴板或主选区里 `mime` 格式的内容。
    pub async fn read_selection(
        &self,
        target: SelectionTarget,
        mime: &str,
    ) -> Result<Vec<u8>, WaylandDataDeviceError> {
        let (reply, read) = oneshot::channel();
        self.send(Command::ReadSelection {
            target,
            mime: mime.to_owned(),
            read: Box::new(move |result| {
                let _ = reply.send(result);
            }),
        })?;
        read.await
            .map_err(|_| WaylandDataDeviceError::WorkerStopped)?
            .map_err(|details| WaylandDataDeviceError::Read {
                mime: mime.to_owned(),
                details,
            })
    }

    /// 剪贴板或主选区里的文字，现在就要（给同步读剪贴板的界面）。最多等 [`TEXT_READ_TIMEOUT`]。
    pub fn read_text_now(&self, target: SelectionTarget) -> Option<String> {
        let deadline = Instant::now() + TEXT_READ_TIMEOUT;
        let (reply, formats) = mpsc::sync_channel(1);
        self.send(Command::SelectionFormats {
            target,
            formats: Box::new(move |formats| {
                let _ = reply.send(formats);
            }),
        })
        .ok()?;
        let offered = formats
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()?;
        let mime = TEXT_MIME_TYPES
            .into_iter()
            .find(|mime| offered.iter().any(|offered| offered == mime))?;
        let (reply, read) = mpsc::sync_channel(1);
        self.send(Command::ReadSelection {
            target,
            mime: mime.to_owned(),
            read: Box::new(move |result| {
                let _ = reply.send(result);
            }),
        })
        .ok()?;
        let bytes = read
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()?
            .ok()?;
        // 文字格式按 RFC 2046 用 CRLF 换行，程序里要的是 LF。
        Some(
            String::from_utf8_lossy(&bytes)
                .replace("\r\n", "\n")
                .replace('\r', "\n"),
        )
    }

    fn send(&self, command: Command) -> Result<(), WaylandDataDeviceError> {
        self.worker
            .commands
            .send(command)
            .map_err(|_| WaylandDataDeviceError::WorkerStopped)
    }

    /// 测试里拿走发给线程的命令。
    #[cfg(test)]
    pub(super) fn parked_commands(&self) -> std::sync::MutexGuard<'_, channel::Channel<Command>> {
        match &self.worker._link {
            WorkerLink::Parked { _commands } => _commands.lock().unwrap(),
            WorkerLink::Thread { .. } => panic!("the worker thread takes its own commands"),
        }
    }
}

/// 挂在数据设备上的一个窗口：从它拖出去、拖进它。drop 时摘下来，返回时线程已不再碰这个窗口的面，
/// 窗口随后关掉不会被用到已经销毁的面。
pub struct WaylandWindowDnd {
    device: WaylandDataDevice,
    window: WindowKey,
}

impl std::fmt::Debug for WaylandWindowDnd {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WaylandWindowDnd")
            .field("window", &self.window)
            .finish()
    }
}

impl WaylandWindowDnd {
    /// 不带线程的窗口：别的 crate 的测试只看拖动有没有交出去。
    #[cfg(any(test, feature = "test-support"))]
    pub fn without_worker() -> Self {
        Self {
            device: WaylandDataDevice::without_thread(),
            window: WindowKey::unique(),
        }
    }

    pub fn data_device(&self) -> &WaylandDataDevice {
        &self.device
    }

    /// 从这个窗口拖出 `paths`：要等这个窗口上一次还按着的左键（见线程那头）。
    pub fn start_file_drag(
        &self,
        paths: Vec<PathBuf>,
        icon: WaylandFileDragIcon,
    ) -> Result<WaylandFileDragSessionId, WaylandDndCommandError> {
        if paths.is_empty() {
            return Err(WaylandDndCommandError::NoPaths);
        }
        let session_id = WaylandFileDragSessionId::unique();
        self.device
            .send(Command::StartFileDrag {
                window: self.window,
                session_id,
                paths,
                icon,
            })
            .map_err(|_| WaylandDndCommandError::WorkerStopped)?;
        Ok(session_id)
    }

    #[cfg(test)]
    pub(super) fn key(&self) -> WindowKey {
        self.window
    }
}

impl Drop for WaylandWindowDnd {
    fn drop(&mut self) {
        #[cfg(any(test, feature = "test-support"))]
        if let WorkerLink::Parked { .. } = &self.device.worker._link {
            return;
        }
        let (detached, detaching) = mpsc::sync_channel(1);
        if self
            .device
            .send(Command::DetachWindow {
                window: self.window,
                detached,
            })
            .is_ok()
        {
            // 线程不做会被别人卡住的事，等它不会卡住调用方；线程已经退了时这里马上返回。
            let _ = detaching.recv();
        }
    }
}
