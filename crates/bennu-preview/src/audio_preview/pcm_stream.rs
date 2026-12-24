//! ffmpeg 解出的 PCM 怎么送进声卡：一个播放会话声卡只开一次、只有一个音源，跳转时换的是音源背后的
//! ffmpeg 流，调用方不用等。
//!
//! 线程分工：每条流一个读线程（ffmpeg stdout → 块）和一个 stderr 线程（只留尾部，
//! 防止管道写满把 ffmpeg 卡死）；声卡回调线程只做 `try_recv`，拿不到数据就补静音，
//! 永远不阻塞。

use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::preview_config::PlaybackSpeed;

/// 每块的帧数与通道里最多压几块：48 kHz 立体声约半秒。暂停时音源不取数据，
/// 通道满了读线程停下，ffmpeg 再被管道背压挂起，不占 CPU。
const FRAMES_PER_CHUNK: usize = 4096;
const BUFFERED_CHUNKS: usize = 6;
const STDERR_TAIL_BYTES: usize = 4 * 1024;
const F32_BYTES: usize = std::mem::size_of::<f32>();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PcmFormat {
    pub channels: u16,
    pub sample_rate: u32,
}

impl PcmFormat {
    fn channel_count(self) -> usize {
        usize::from(self.channels)
    }
}

/// 通道里送的东西：一块采样，或「又从头来一遍」（单曲循环时读线程接着送下一遍）。
pub(crate) enum PcmChunk {
    Samples(Vec<f32>),
    Restart,
}

/// 从 `start` 开始、按 `speed` 倍速的一条解码流。`first_chunk` 是启动时为确认能解码而先取出的一块。
pub(crate) struct PcmStream {
    start: Duration,
    speed: PlaybackSpeed,
    first_chunk: Option<Vec<f32>>,
    chunks: Receiver<PcmChunk>,
}

impl PcmStream {
    #[cfg(test)]
    pub(crate) fn of_chunks(chunks: Receiver<PcmChunk>) -> Self {
        Self {
            start: Duration::ZERO,
            speed: PlaybackSpeed::NORMAL,
            first_chunk: None,
            chunks,
        }
    }

    /// 等到第一块数据或 ffmpeg 退出。解不了的文件（没有音轨、MIDI 之类）在这里就报错，
    /// 不会先进入「播放中」再变成错误。
    pub(crate) fn wait_for_audio(&mut self, failure: &StreamFailure) -> Result<(), String> {
        match self.chunks.recv() {
            Ok(PcmChunk::Samples(chunk)) => {
                self.first_chunk = Some(chunk);
                Ok(())
            }
            // 读线程只在完整读完一遍、而且读到过采样之后才会发 Restart，第一块不会是它。
            Ok(PcmChunk::Restart) | Err(_) => Err(failure
                .take()
                .unwrap_or_else(|| "the file has no playable audio".to_owned())),
        }
    }
}

/// 当前流的 ffmpeg 自己失败时留下的说明；被我们换掉而杀死的流不写。
#[derive(Default)]
pub(crate) struct StreamFailure(Mutex<Option<String>>);

impl StreamFailure {
    pub(crate) fn record(&self, message: String) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message);
    }

    pub(crate) fn take(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }
}

/// `track` 是第几条音轨（`-map 0:a:N`）：音频文件是 0，视频可以选。
pub(crate) fn spawn_pcm_stream(
    path: &Path,
    track: usize,
    start: Duration,
    speed: PlaybackSpeed,
    format: PcmFormat,
    failure: Arc<StreamFailure>,
    repeat: Arc<AtomicBool>,
) -> std::io::Result<PcmStream> {
    // 第一遍在这里起：没装 ffmpeg 之类的启动错误直接还给调用方。
    let first_pass = ffmpeg_pcm_command(path, track, start, speed, format).spawn()?;
    let (sender, chunks) = sync_channel(BUFFERED_CHUNKS);
    let channels = format.channel_count();
    let path = path.to_path_buf();
    thread::Builder::new()
        .name("audio-preview-pcm".to_owned())
        .spawn(move || {
            let mut child = first_pass;
            loop {
                let PassEnd::Completed { produced: true } =
                    pump_pass(child, &sender, channels, &failure)
                else {
                    return;
                };
                // 单曲循环：通道里还缓着约半秒，趁这时从头再起一遍接着送，听不出缝。
                if !repeat.load(Ordering::Acquire) || sender.send(PcmChunk::Restart).is_err() {
                    return;
                }
                child =
                    match ffmpeg_pcm_command(&path, track, Duration::ZERO, speed, format).spawn() {
                        Ok(child) => child,
                        Err(error) => {
                            failure.record(format!("could not start ffmpeg: {error}"));
                            return;
                        }
                    };
            }
            // 线程结束时 sender 才释放：失败说明先写好，接收端看到断开时一定读得到。
        })?;
    Ok(PcmStream {
        start,
        speed,
        first_chunk: None,
        chunks,
    })
}

fn ffmpeg_pcm_command(
    path: &Path,
    track: usize,
    start: Duration,
    speed: PlaybackSpeed,
    format: PcmFormat,
) -> Command {
    let mut command =
        tool_confinement::std_command("ffmpeg", &tool_confinement::ToolAccess::reading(path));
    command.args(["-nostdin", "-hide_banner", "-v", "error"]);
    if start > Duration::ZERO {
        // 放在 -i 前是输入端跳转：先按索引快速定位，再解码丢弃到精确位置。
        command
            .arg("-ss")
            .arg(format!("{:.3}", start.as_secs_f64()));
    }
    command
        .arg("-i")
        .arg(path)
        .arg("-map")
        .arg(format!("0:a:{track}"))
        .args(["-vn", "-sn", "-dn"]);
    if speed != PlaybackSpeed::NORMAL {
        // atempo 变速不变调；重采样式的变速声音会跟着变尖变粗。
        command.arg("-af").arg(format!("atempo={}", speed.factor()));
    }
    command
        .arg("-ac")
        .arg(format.channels.to_string())
        .arg("-ar")
        .arg(format.sample_rate.to_string())
        .args(["-f", "f32le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

enum PassEnd {
    /// 接收端没了（被跳转换掉或会话结束），ffmpeg 已被杀掉。
    ReceiverGone,
    /// ffmpeg 自己失败，说明已写进 `StreamFailure`。
    Failed,
    Completed {
        produced: bool,
    },
}

/// 把一个 ffmpeg 的输出全部送进通道。
fn pump_pass(
    mut child: Child,
    sender: &SyncSender<PcmChunk>,
    channels: usize,
    failure: &StreamFailure,
) -> PassEnd {
    let stderr_tail = child.stderr.take().and_then(|stderr| {
        thread::Builder::new()
            .name("audio-preview-stderr".to_owned())
            .spawn(move || read_stderr_tail(stderr))
            .ok()
    });
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return PassEnd::Failed;
    };
    let mut bytes = vec![0_u8; FRAMES_PER_CHUNK * channels * F32_BYTES];
    let mut produced = false;
    loop {
        let filled = read_until_full(&mut stdout, &mut bytes);
        let whole_frames = filled - filled % (channels * F32_BYTES);
        if whole_frames > 0 {
            let samples = bytes[..whole_frames]
                .as_chunks::<F32_BYTES>()
                .0
                .iter()
                .map(|sample| f32::from_le_bytes(*sample))
                .collect();
            if sender.send(PcmChunk::Samples(samples)).is_err() {
                // 主动杀掉，不算失败。
                let _ = child.kill();
                let _ = child.wait();
                return PassEnd::ReceiverGone;
            }
            produced = true;
        }
        if filled < bytes.len() {
            break;
        }
    }
    drop(stdout);
    let status = child.wait();
    let tail = stderr_tail
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    match status {
        Ok(status) if status.success() => PassEnd::Completed { produced },
        Ok(status) => {
            failure.record(ffmpeg_failure_message(&tail, &status.to_string()));
            PassEnd::Failed
        }
        Err(error) => {
            failure.record(ffmpeg_failure_message(&tail, &error.to_string()));
            PassEnd::Failed
        }
    }
}

/// 读满缓冲区或读到结尾，返回读到的字节数；读出错按结尾处理（随后看退出码）。
fn read_until_full(reader: &mut impl Read, buffer: &mut [u8]) -> usize {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) | Err(_) => break,
            Ok(read) => filled += read,
        }
    }
    filled
}

fn read_stderr_tail(mut stderr: ChildStderr) -> String {
    let mut tail = Vec::new();
    let mut buffer = [0_u8; 1024];
    while let Ok(read) = stderr.read(&mut buffer) {
        if read == 0 {
            break;
        }
        tail.extend_from_slice(&buffer[..read]);
        if tail.len() > STDERR_TAIL_BYTES {
            tail.drain(..tail.len() - STDERR_TAIL_BYTES);
        }
    }
    String::from_utf8_lossy(&tail).trim().to_owned()
}

fn ffmpeg_failure_message(stderr_tail: &str, status: &str) -> String {
    // ffmpeg 的最后一行通常就是结论（如 "Stream map '0:a:0' matches no streams."）。
    match stderr_tail
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
    {
        Some(line) => line.trim().to_owned(),
        None => format!("ffmpeg exited with {status}"),
    }
}

/// 声音放到哪了。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SoundPosition {
    pub position: Duration,
    /// 正在往前放；还没放出来、断了、放完了时停在 `position`。
    pub advancing: bool,
}

/// 运行时（界面线程）与声卡回调线程之间的交接处：待换上的流、放到哪了、是否播完。
pub(crate) struct PlaybackExchange {
    playhead: Mutex<Playhead>,
    ended: AtomicBool,
    failure: Arc<StreamFailure>,
    /// 单曲循环开关：读线程每读完一遍看一次。
    repeat: Arc<AtomicBool>,
}

struct Playhead {
    /// 排着队、还没换上的流。
    pending: Option<PcmStream>,
    /// 正在放的这条流（循环时是这一遍）从原文件的哪一刻开始。
    from: Duration,
    /// 交给声卡的最后一帧是原文件的哪一刻，它什么时候放完。
    until: Duration,
    until_at: Instant,
    speed: PlaybackSpeed,
}

impl PlaybackExchange {
    pub(crate) fn new() -> Self {
        Self {
            playhead: Mutex::new(Playhead {
                pending: None,
                from: Duration::ZERO,
                until: Duration::ZERO,
                until_at: Instant::now(),
                speed: PlaybackSpeed::NORMAL,
            }),
            ended: AtomicBool::new(false),
            failure: Arc::new(StreamFailure::default()),
            repeat: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn failure(&self) -> &Arc<StreamFailure> {
        &self.failure
    }

    pub(crate) fn repeat(&self) -> &Arc<AtomicBool> {
        &self.repeat
    }

    /// 新流排队，声卡要下一块时换上；旧流随即被丢弃，它的 ffmpeg 被读线程杀掉。
    pub(crate) fn replace_stream(&self, stream: PcmStream) {
        self.lock().pending = Some(stream);
    }

    /// 从 0 放起，交到了 `until`，在 `until_at` 放完。
    #[cfg(test)]
    pub(crate) fn hand_over(&self, until: Duration, until_at: Instant) {
        let mut playhead = self.lock();
        playhead.until = until;
        playhead.until_at = until_at;
    }

    /// `now` 这一刻听到的是原文件的哪里。还没换上的跳转按目标位置算，进度条不会先跳回旧位置。
    pub(crate) fn sound_position(&self, now: Instant) -> SoundPosition {
        let playhead = self.lock();
        let held = |position| SoundPosition {
            position,
            advancing: false,
        };
        if let Some(stream) = &playhead.pending {
            return held(stream.start);
        }
        let left = playhead
            .until_at
            .saturating_duration_since(now)
            .mul_f64(playhead.speed.factor());
        if left.is_zero() {
            return held(playhead.until);
        }
        // 缓冲里最前面的那一段还没轮到这条流：停在它的开头。
        match playhead.until.checked_sub(left) {
            Some(position) if position > playhead.from => SoundPosition {
                position,
                advancing: true,
            },
            Some(_) | None => held(playhead.from),
        }
    }

    /// 放完了：流到头了，交出去的也都放出来了。
    pub(crate) fn has_ended(&self, now: Instant) -> bool {
        let playhead = self.lock();
        self.ended.load(Ordering::Acquire) && playhead.pending.is_none() && now >= playhead.until_at
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Playhead> {
        self.playhead
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// 声卡背后唯一的音源：从当前流取块，流断了就标记播完、没有声音，直到下一次跳转换上新流。
pub(crate) struct FfmpegPcmSource {
    exchange: Arc<PlaybackExchange>,
    format: PcmFormat,
    chunks: Option<Receiver<PcmChunk>>,
    chunk: Vec<f32>,
    next_sample: usize,
    from: Duration,
    speed: PlaybackSpeed,
    /// 从 `from` 起交出去几帧。
    frames: u64,
}

impl FfmpegPcmSource {
    pub(crate) fn new(exchange: Arc<PlaybackExchange>, format: PcmFormat) -> Self {
        Self {
            exchange,
            format,
            chunks: None,
            chunk: Vec::new(),
            next_sample: 0,
            from: Duration::ZERO,
            speed: PlaybackSpeed::NORMAL,
            frames: 0,
        }
    }

    pub(crate) fn sample_rate(&self) -> f64 {
        f64::from(self.format.sample_rate)
    }

    /// 有排着队的流就换上；接下来那一帧在 `heard_at` 放出来。界面线程只在一瞬间拿着锁，拿不到就下一块再换，
    /// 声卡线程不等。
    pub(crate) fn take_replacement(&mut self, heard_at: Instant) {
        let Ok(mut playhead) = self.exchange.playhead.try_lock() else {
            return;
        };
        let Some(mut stream) = playhead.pending.take() else {
            return;
        };
        playhead.from = stream.start;
        playhead.until = stream.start;
        playhead.until_at = heard_at;
        playhead.speed = stream.speed;
        self.exchange.ended.store(false, Ordering::Release);
        self.chunk = stream.first_chunk.take().unwrap_or_default();
        self.next_sample = 0;
        self.chunks = Some(stream.chunks);
        self.from = stream.start;
        self.speed = stream.speed;
        self.frames = 0;
    }

    /// 下一帧，一个声道一个采样；数据没跟上或者放完了是 `None`。
    pub(crate) fn next_frame(&mut self) -> Option<&[f32]> {
        if self.next_sample >= self.chunk.len() && !self.refill() {
            return None;
        }
        let first = self.next_sample;
        self.next_sample += self.format.channel_count();
        self.frames += 1;
        Some(&self.chunk[first..self.next_sample])
    }

    /// 交出去的最后一帧在 `heard_out_at` 放完。锁被界面拿着就不记：下一块会记新的。
    pub(crate) fn report(&self, heard_out_at: Instant) {
        let Ok(mut playhead) = self.exchange.playhead.try_lock() else {
            return;
        };
        let played = self.frames as f64 / self.sample_rate() * self.speed.factor();
        playhead.from = self.from;
        playhead.until = self.from + Duration::from_secs_f64(played);
        playhead.until_at = heard_out_at;
    }

    /// 当前块用完后取下一块；成功返回 true。
    fn refill(&mut self) -> bool {
        self.chunk.clear();
        self.next_sample = 0;
        let Some(chunks) = &self.chunks else {
            return false;
        };
        match chunks.try_recv() {
            Ok(PcmChunk::Samples(chunk)) => {
                self.chunk = chunk;
                true
            }
            // 单曲循环的下一遍：进度从 0 重新数。
            Ok(PcmChunk::Restart) => {
                self.from = Duration::ZERO;
                self.frames = 0;
                self.refill()
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.chunks = None;
                self.exchange.ended.store(true, Ordering::Release);
                false
            }
        }
    }
}

#[cfg(test)]
#[path = "pcm_stream_tests.rs"]
mod tests;
