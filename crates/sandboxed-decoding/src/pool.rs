//! 起 `bennu-decoder`、复用、收回、杀掉。
//!
//! 一个进程同时只做一件事：崩了能确定是哪个文件，一个文件弄坏的堆也影响不到别的文件。处理完放回
//! 池里接下一个；空闲 [`IDLE_EXIT`] 就杀掉。请求的 future 被丢掉（切走预览、关窗口）或出错时，正在做
//! 它的进程直接杀掉：解码库中途停不下来，进程也不能半途复用。
//!
//! 池里只放普通的 fd 和子进程，不放和某个 tokio 运行时绑着的东西：借出时才把 socket 注册到当前运行时，
//! 还回来时注销。空闲退出、给杀掉的进程收尸由一个后台线程做，不依赖哪个运行时还活着。

use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rustix::io::Errno;
use rustix::net::{AddressFamily, SocketFlags, SocketType};
use tokio::io::unix::AsyncFd;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::budget::{MemoryBudget, MemoryReservation};
use crate::ffmpeg_still::{FfmpegStillError, LastProbed, StillPlan};
use crate::fonts::{answer_font_request, FontFiles};
use crate::protocol::{ParentMessage, Reply, Request, WorkerMessage, PROTOCOL_VERSION};
use crate::transport::{
    decode, encode, recv_raw, send_encoded, Received, RecvError, MAX_DATAGRAM_BYTES,
};
use crate::{DecodeError, ProtocolError};

/// 缩略图最多 8 路并行，再加预览原图、动图、SVG 预览各一个。
const MAX_WORKERS: usize = 12;
const IDLE_EXIT: Duration = Duration::from_secs(5);
/// 一次请求最长这么久（含用户在 SQLite 预览里输的 SQL）；会话里每一次渲染、动图的每一帧也一样。
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// 一轮里 worker 最多要这么多次内存、字体。正常的 SVG 用到的字体、缺字的文字系统都是个位数（worker 自己
/// 也只问 64 次），整图解码要一两次内存；这是主程序这边的硬上限，不信 worker 的自觉。
const MAX_ASKS_PER_TURN: usize = 128;
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// socket 断了以后等进程退出、好说清它是怎么死的，最多等这么久。
const EXIT_WAIT: Duration = Duration::from_millis(500);

pub struct DecoderPool {
    inner: Arc<PoolInner>,
}

struct PoolInner {
    program: Result<PathBuf, String>,
    slots: Arc<Semaphore>,
    budget: MemoryBudget,
    last_probed: LastProbed,
    fonts: OnceLock<Arc<dyn FontFiles>>,
    keeper: Arc<Keeper>,
}

impl DecoderPool {
    /// 本进程共用的一个池。解码程序按 [`decoder_program`] 找。
    pub fn shared() -> &'static Self {
        static POOL: OnceLock<DecoderPool> = OnceLock::new();
        POOL.get_or_init(|| Self::with_program(decoder_program()))
    }

    pub fn with_program(program: Result<PathBuf, String>) -> Self {
        Self {
            inner: Arc::new(PoolInner {
                program,
                slots: Arc::new(Semaphore::new(MAX_WORKERS)),
                budget: MemoryBudget::new(),
                last_probed: LastProbed::default(),
                fonts: OnceLock::new(),
                keeper: Keeper::start(),
            }),
        }
    }

    /// SVG 里的文字向主程序要字体时，从这里找字体文件。只设一次。
    pub fn set_font_files(&self, fonts: Arc<dyn FontFiles>) {
        let _ = self.inner.fonts.set(fonts);
    }

    pub fn memory_budget(&self) -> &MemoryBudget {
        &self.inner.budget
    }

    /// 内置解码器不认的图，ffmpeg 该解哪一路、多大。
    pub(crate) async fn still_plan(&self, path: &Path) -> Result<StillPlan, FfmpegStillError> {
        self.inner.last_probed.plan(path, &self.inner.budget).await
    }

    /// 发一个请求（`fds` 跟着它：源文件在前），等到回复。中途 worker 要内存预算、要字体由这里应答。
    pub(crate) async fn request(
        &self,
        request: Request,
        fds: &[BorrowedFd<'_>],
    ) -> Result<Received<Reply>, DecodeError> {
        let mut lease = self.lease().await?;
        let reply = lease.exchange(request, fds).await?;
        lease.finish();
        Ok(reply)
    }

    /// 借一个 worker：先拿空闲的，没有就起一个。占着一个名额直到还回去或丢掉。
    pub(crate) async fn lease(&self) -> Result<Lease, DecodeError> {
        let permit = Arc::clone(&self.inner.slots)
            .acquire_owned()
            .await
            .map_err(|_| DecodeError::Unavailable("the decoder pool is closed".to_owned()))?;
        let worker = match self.inner.keeper.take_idle() {
            Some(worker) => worker,
            None => {
                let program = self
                    .inner
                    .program
                    .clone()
                    .map_err(DecodeError::Unavailable)?;
                Worker::start(&program)?
            }
        };
        let mut lease = Lease {
            connection: Some(Connection::register(worker)?),
            pool: Arc::clone(&self.inner),
            _permit: permit,
            reservations: Vec::new(),
        };
        if !lease.connection().worker.greeted {
            lease.greet().await?;
        }
        Ok(lease)
    }
}

/// 借出去的 worker，socket 注册在当前运行时。`finish` 还回池里；直接丢掉（取消、出错）就杀掉它。
pub(crate) struct Lease {
    connection: Option<Connection>,
    pool: Arc<PoolInner>,
    _permit: OwnedSemaphorePermit,
    /// 这次请求要到的内存预算，回复到了（或丢掉）时一起还。
    reservations: Vec<MemoryReservation>,
}

impl Lease {
    fn connection(&mut self) -> &mut Connection {
        self.connection
            .as_mut()
            .expect("a lease holds its worker until it ends")
    }

    async fn greet(&mut self) -> Result<(), DecodeError> {
        let hello = tokio::time::timeout(HELLO_TIMEOUT, self.connection().recv())
            .await
            .map_err(|_| DecodeError::Unavailable("bennu-decoder did not start".to_owned()))??;
        match hello.message {
            WorkerMessage::Hello { protocol } if protocol == PROTOCOL_VERSION => {
                self.connection().worker.greeted = true;
                Ok(())
            }
            WorkerMessage::Hello { .. } => Err(DecodeError::VersionMismatch),
            other => Err(DecodeError::Protocol(format!(
                "expected hello, got {other:?}"
            ))),
        }
    }

    pub(crate) async fn send(
        &mut self,
        message: &ParentMessage,
        fds: &[BorrowedFd<'_>],
    ) -> Result<(), DecodeError> {
        self.connection().send(message, fds).await
    }

    /// 收下一条不是预算、字体的消息（回复，或者动图的一帧）——这是 worker 的一轮。一轮里 worker 自己花的
    /// 时间合起来最多 [`REQUEST_TIMEOUT`]：中途要东西不重新计时（不然被攻破的 worker 每隔一会儿要一次字体，
    /// 就能一直占着共享的内存预算）；主程序排队等预算的时间不算它的。一轮里最多要 [`MAX_ASKS_PER_TURN`] 次，
    /// 要的内存合起来不能超过整个预算（超过就永远等不到，等于卡死自己和所有排在后面的解码）。
    pub(crate) async fn next(&mut self) -> Result<Received<WorkerMessage>, DecodeError> {
        let mut remaining = REQUEST_TIMEOUT;
        let mut asks = 0usize;
        loop {
            let waiting = Instant::now();
            let received = tokio::time::timeout(remaining, self.connection().recv())
                .await
                .map_err(|_| DecodeError::TimedOut)??;
            remaining = remaining.saturating_sub(waiting.elapsed());
            if matches!(
                received.message,
                WorkerMessage::NeedMemory { .. }
                    | WorkerMessage::NeedFont(_)
                    | WorkerMessage::NeedFallbackFont { .. }
            ) {
                asks += 1;
                if asks > MAX_ASKS_PER_TURN {
                    return Err(DecodeError::Protocol(
                        "the decoder asked for too much during one request".to_owned(),
                    ));
                }
            }
            match received.message {
                WorkerMessage::NeedMemory { bytes } => {
                    if !self.pool.budget.can_ever_grant(&self.reservations, bytes) {
                        return Err(DecodeError::Protocol(
                            "the decoder asked for more memory than the whole budget".to_owned(),
                        ));
                    }
                    let reservation = self.pool.budget.reserve(bytes).await;
                    self.reservations.push(reservation);
                    self.send(&ParentMessage::MemoryGranted, &[]).await?;
                }
                WorkerMessage::NeedFont(ref query) => {
                    let font =
                        answer_font_request(self.pool.fonts.get(), |fonts| fonts.matching(query));
                    self.send_font(font).await?;
                }
                WorkerMessage::NeedFallbackFont { ch } => {
                    let font =
                        answer_font_request(self.pool.fonts.get(), |fonts| fonts.covering(ch));
                    self.send_font(font).await?;
                }
                WorkerMessage::Panicked(message) => {
                    return Err(DecodeError::Crashed(format!("panicked: {message}")));
                }
                WorkerMessage::Hello { .. } => {
                    return Err(DecodeError::Protocol("unexpected second hello".to_owned()))
                }
                _ => return Ok(received),
            }
        }
    }

    async fn send_font(&mut self, font: Option<(OwnedFd, u32)>) -> Result<(), DecodeError> {
        match font {
            Some((file, face_index)) => {
                self.send(&ParentMessage::FontFile { face_index }, &[file.as_fd()])
                    .await
            }
            None => self.send(&ParentMessage::NoFont, &[]).await,
        }
    }

    /// 这个 worker 往文件里写最多到这么大（内核在超出的那次写上直接杀掉它）。只调低不调回：调过的 worker
    /// 用完不还回池里，丢掉 lease 就杀掉。
    pub(crate) fn limit_written_file_size(&mut self, bytes: u64) -> Result<(), DecodeError> {
        let pid = rustix::process::Pid::from_raw(self.connection().worker.child.id() as i32)
            .ok_or_else(|| DecodeError::Unavailable("the decoder has no process id".to_owned()))?;
        rustix::process::prlimit(
            Some(pid),
            rustix::process::Resource::Fsize,
            rustix::process::Rlimit {
                current: Some(bytes),
                maximum: Some(bytes),
            },
        )
        .map(drop)
        .map_err(|error| DecodeError::Unavailable(format!("could not limit the decoder: {error}")))
    }

    pub(crate) async fn exchange(
        &mut self,
        request: Request,
        fds: &[BorrowedFd<'_>],
    ) -> Result<Received<Reply>, DecodeError> {
        self.send(&ParentMessage::Request(request), fds).await?;
        let received = self.next().await?;
        match received.message {
            WorkerMessage::Reply(reply) => Ok(Received {
                message: reply,
                fds: received.fds,
            }),
            other => Err(DecodeError::Protocol(format!(
                "expected a reply, got {other:?}"
            ))),
        }
    }

    /// 这次请求做完了：worker 回池里，预算还回去。
    pub(crate) fn finish(mut self) {
        self.reservations.clear();
        if let Some(connection) = self.connection.take() {
            self.pool.keeper.put_idle(connection.unregister());
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            self.pool.keeper.kill(connection.worker.child);
        }
    }
}

/// 一个活着的 worker：子进程和 socket（非阻塞）。
struct Worker {
    child: Child,
    socket: OwnedFd,
    greeted: bool,
}

impl Worker {
    /// socket 当 stdin 交过去：标准库这样能用 posix_spawn（vfork），不用为了摆 fd 而 fork 整个大进程。
    /// stderr 跟主程序走（日志里能看到 worker 说了什么）；崩溃的原因另从 socket 和退出状态拿。
    fn start(program: &Path) -> Result<Self, DecodeError> {
        let (ours, theirs) = rustix::net::socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )
        .map_err(|error| DecodeError::Unavailable(error.to_string()))?;
        let child = Command::new(program)
            .env_clear()
            .stdin(Stdio::from(theirs))
            .stdout(Stdio::null())
            .spawn()
            .map_err(|error| {
                DecodeError::Unavailable(format!("could not start {}: {error}", program.display()))
            })?;
        rustix::io::ioctl_fionbio(&ours, true)
            .map_err(|error| DecodeError::Unavailable(error.to_string()))?;
        Ok(Self {
            child,
            socket: ours,
            greeted: false,
        })
    }
}

/// 借出期间的 worker：socket 注册在借它的那个运行时上。`socket` 写在前面：先从运行时注销，再关 fd。
struct Connection {
    socket: AsyncFd<BorrowedFdHolder>,
    worker: Worker,
}

/// `AsyncFd` 要一个拥有 fd 的值；fd 本身仍归 `Worker`，这里只借它的编号，注销时交回。
struct BorrowedFdHolder(std::os::fd::RawFd);

impl std::os::fd::AsRawFd for BorrowedFdHolder {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.0
    }
}

impl Connection {
    fn register(worker: Worker) -> Result<Self, DecodeError> {
        use std::os::fd::AsRawFd;
        // SAFETY: fd 归 `worker`，它和这个注册放在同一个 `Connection` 里：`socket` 先析构，
        // `unregister` 先拿回注册再交出 worker，注册着的时候 fd 一直开着。
        let socket = unsafe { AsyncFd::register(BorrowedFdHolder(worker.socket.as_raw_fd())) }
            .map_err(|error| DecodeError::Unavailable(error.to_string()))?;
        Ok(Self { socket, worker })
    }

    /// 从运行时上注销，交回 worker（下次可能在别的运行时上借出去）。
    fn unregister(self) -> Worker {
        let Self { socket, worker } = self;
        // 拿回里面的 fd 就从反应器上注销了（fd 本身归 `worker`，这里不关）。
        let _registration_released = socket.into_inner();
        worker
    }

    async fn send(
        &mut self,
        message: &ParentMessage,
        fds: &[BorrowedFd<'_>],
    ) -> Result<(), DecodeError> {
        let encoded = encode(message).map_err(protocol_error)?;
        loop {
            let mut ready = self
                .socket
                .writable()
                .await
                .map_err(|error| DecodeError::Unavailable(error.to_string()))?;
            let fd = self.worker.socket.as_fd();
            match ready.try_io(|_| send_encoded(fd, &encoded, fds).map_err(io::Error::from)) {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(error)) if error.kind() == io::ErrorKind::Interrupted => continue,
                Ok(Err(_)) => return Err(self.crashed().await),
                Err(_would_block) => continue,
            }
        }
    }

    async fn recv(&mut self) -> Result<Received<WorkerMessage>, DecodeError> {
        let mut buffer = vec![0; MAX_DATAGRAM_BYTES];
        loop {
            let mut ready = self
                .socket
                .readable()
                .await
                .map_err(|error| DecodeError::Unavailable(error.to_string()))?;
            let fd = self.worker.socket.as_fd();
            let outcome = ready.try_io(|_| match recv_raw(fd, &mut buffer) {
                Err(RecvError::Io(Errno::AGAIN)) => Err(io::ErrorKind::WouldBlock.into()),
                other => Ok(other),
            });
            match outcome {
                Err(_would_block) => continue,
                Ok(Err(_)) => unreachable!("only would-block is turned into an io error"),
                Ok(Ok(Ok(Some((length, fds))))) => {
                    return decode(&buffer[..length], fds).map_err(protocol_error)
                }
                Ok(Ok(Ok(None))) => return Err(self.crashed().await),
                Ok(Ok(Err(RecvError::Io(Errno::INTR)))) => continue,
                Ok(Ok(Err(RecvError::Io(_)))) => return Err(self.crashed().await),
                Ok(Ok(Err(RecvError::Protocol(error)))) => return Err(protocol_error(error)),
            }
        }
    }

    async fn crashed(&mut self) -> DecodeError {
        DecodeError::Crashed(self.exit_status().await)
    }

    /// socket 断了：等进程退出（最多一会儿），说清它是怎么死的。
    async fn exit_status(&mut self) -> String {
        let deadline = Instant::now() + EXIT_WAIT;
        loop {
            match self.worker.child.try_wait() {
                Ok(Some(status)) => {
                    return match status.signal() {
                        Some(signal) if signal == rustix::process::Signal::SYS.as_raw() => {
                            "stopped by the sandbox (a forbidden system call)".to_owned()
                        }
                        Some(signal) => format!("killed by signal {signal}"),
                        None => format!("exited with {status}"),
                    }
                }
                Ok(None) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                _ => return "stopped answering".to_owned(),
            }
        }
    }
}

/// 后台线程：空闲够久的 worker 杀掉，杀掉的进程收尸（不收会一直是僵尸进程）。
struct Keeper {
    state: Mutex<KeeperState>,
    changed: Condvar,
}

#[derive(Default)]
struct KeeperState {
    idle: VecDeque<(Worker, Instant)>,
    dying: Vec<Child>,
}

impl Keeper {
    fn start() -> Arc<Self> {
        let keeper = Arc::new(Self {
            state: Mutex::new(KeeperState::default()),
            changed: Condvar::new(),
        });
        let background = Arc::clone(&keeper);
        std::thread::Builder::new()
            .name("bennu-decoder-keeper".to_owned())
            .spawn(move || background.run())
            .expect("the decoder keeper thread must start");
        keeper
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, KeeperState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn take_idle(&self) -> Option<Worker> {
        self.lock().idle.pop_back().map(|(worker, _)| worker)
    }

    fn put_idle(&self, worker: Worker) {
        self.lock().idle.push_back((worker, Instant::now()));
        self.changed.notify_one();
    }

    fn kill(&self, mut child: Child) {
        let _ = child.kill();
        self.lock().dying.push(child);
        self.changed.notify_one();
    }

    fn run(&self) {
        let mut state = self.lock();
        loop {
            for mut child in std::mem::take(&mut state.dying) {
                drop(state);
                // 已经发了 SIGKILL，很快就死；在这个线程里等，不占别人。
                let _ = child.wait();
                state = self.lock();
            }
            let now = Instant::now();
            while let Some((_, since)) = state.idle.front() {
                if now.duration_since(*since) < IDLE_EXIT {
                    break;
                }
                let (worker, _) = state.idle.pop_front().expect("front exists");
                let mut child = worker.child;
                let _ = child.kill();
                state.dying.push(child);
            }
            if !state.dying.is_empty() {
                continue;
            }
            state = match state.idle.front() {
                Some((_, since)) => {
                    let wait = IDLE_EXIT.saturating_sub(since.elapsed());
                    self.changed
                        .wait_timeout(state, wait)
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .0
                }
                None => self
                    .changed
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
            };
        }
    }
}

fn protocol_error(error: ProtocolError) -> DecodeError {
    DecodeError::Protocol(error.to_string())
}

/// 装在哪找见 `tool_confinement::companion_program`；debug 构建认 `BENNU_DECODER`。
pub fn decoder_program() -> Result<PathBuf, String> {
    tool_confinement::companion_program("bennu-decoder", "BENNU_DECODER")
}
