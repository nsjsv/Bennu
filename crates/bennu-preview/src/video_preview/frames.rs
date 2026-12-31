//! 解出来的画面多大、什么格式，以及怎么让 ffmpeg 这样出帧。
//!
//! 输出 YUV 原样字节（nv12，超过 8 位的用 p010），颜色换算留到画的时候；画面不超过屏幕大小（4K 视频在 1080p 屏幕上按
//! 1080p 解），改窗口大小不重开解码。每帧按片源自己的时间显示（`frame_times`）；屏幕上每秒最多 60 张，超过的（倍速放时也算）
//! 才用 `fps` 滤镜少出几帧。

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use bennu_ui_types::Size;
use display_renderer::CUDA_IN_PCI_ORDER;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tool_confinement::ToolAccess;

use crate::preview_config::PlaybackSpeed;
use crate::video_preview::frame_times;
use crate::video_preview::hwaccel::{HardwareDecoder, KEEP_FRAMES_ON_CARD};
use crate::video_preview::subtitles::{text_subtitle_filter, SubtitleBurn};
use crate::video_preview::{VideoColor, VideoStreamFacts};
use crate::video_surface::{color_params, SampleDepth, VideoPicture};

/// 每帧的时间另外写出来以后，交给 ffmpeg 输出那一头的时间改成一帧挨一帧、每帧都这么多秒：不然它会按帧率补帧、丢帧，
/// 画面和时间就对不上了。比哪一帧都长，它就不会嫌哪一帧太久再补一张。
const EVEN_FRAME_SECONDS: u32 = 1000;
/// 屏幕上每秒最多出这么多帧：更高帧率（或倍速放）的视频少出几帧，省电。
const MAX_FRAME_RATE: u32 = 60;
/// 拿不到帧率时按这个出帧。
const FALLBACK_FRAME_RATE: (u32, u32) = (30, 1);
/// 显卡解的时候给几个解码线程：卡一帧一帧地解，线程多了取帧反而排队（4K 60 帧跟不上）；万一卡解不了这种编码、退回 CPU，
/// 四个也还够。
const CARD_DECODER_THREADS: &str = "4";
/// 只要一帧时给几个解码线程：默认有几个核开几个，每个都压着几帧没压缩的画面，解一帧 4K 10 位 HEVC 要 772 MB；四个
/// 是 355 MB，一样快，CPU 少一半。
const STILL_DECODER_THREADS: &str = "4";
/// 缩放分给几个线程：默认是有几个核用几个，一帧切得太碎，白花两成 CPU。
const FILTER_THREADS: &str = "4";
/// 不知道屏幕多大时（窗口还没显示到屏幕上），按 4K 封顶。
pub const FALLBACK_DISPLAY: Size<u32> = Size::new(3840, 2160);

/// 拖进度条时只解最近的关键帧（快，可能差几秒）；松手、按键跳转要精确到帧。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekPrecision {
    Keyframe,
    Exact,
}

/// 一张单帧让 ffmpeg 怎么解。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StillDecode {
    /// 只解关键帧，一帧之内按片分线程。只要一帧时 ffmpeg 的解码线程照样往后抢先解几十帧才停
    /// （4K 视频每张多花约 3 秒 CPU），只解关键帧时抢先解的也只是关键帧。整条流没有关键帧标记
    /// （逐行刷新编码）时一帧都出不来。
    KeyframesOnly,
    /// 跳到前一个关键帧，解出来的第一帧就要。
    FirstAfterSeek,
    /// 从前一个关键帧解到 `position` 那一帧。
    Exact,
}

/// 一个视频在这块屏幕上的出帧方式：打开时按 ffprobe 信息和屏幕大小定一次。
#[derive(Debug, Clone)]
pub struct FramePlan {
    video_ordinal: usize,
    /// 出来的帧都从这里建：跳转、换倍速重开的每一段共用，画过多大一直记着。
    source: tondo::VideoSource,
    depth: SampleDepth,
    color: VideoColor,
    /// 视频自己的帧率（平均的）；隔行的按场算。
    source_rate: (u32, u32),
    /// 出帧帧率（视频时间）：按倍速从 `source_rate` 定，见 `paced_frame_rate`。
    frame_rate: (u32, u32),
    deinterlace: bool,
    /// 比片源小，而且不用转正、不用去隔行（那两样在内存里做）：显卡会缩的话在卡上缩好再取回来。
    shrinks_as_is: bool,
}

impl FramePlan {
    pub(crate) fn new(video: &VideoStreamFacts, display: Size<u32>) -> Self {
        // 非方形像素在这里拉成方形，显卡只管等比缩放。
        let (natural_width, natural_height) = video.display_size();
        let scale = (f64::from(display.width) / natural_width)
            .min(f64::from(display.height) / natural_height)
            .min(1.0);
        let (frames, seconds) = video.frame_rate.unwrap_or(FALLBACK_FRAME_RATE);
        // 去隔行时每场出一帧：50i 出 50 帧，动作和电视上一样顺。
        let fields = if video.interlaced { 2 } else { 1 };
        let source_rate = (frames * fields, seconds);
        // 10 位的片源照 10 位出：砍到 8 位，天空、暗部的渐变会出一道道色带。
        let depth = if video.color.is_hdr() || video.bit_depth().is_some_and(|bits| bits > 8) {
            SampleDepth::Sixteen
        } else {
            SampleDepth::Eight
        };
        Self {
            video_ordinal: video.ordinal,
            source: source(
                natural_width * scale,
                natural_height * scale,
                depth,
                video.color,
            ),
            depth,
            color: video.color,
            source_rate,
            frame_rate: paced_frame_rate(source_rate, PlaybackSpeed::NORMAL),
            deinterlace: video.interlaced,
            shrinks_as_is: scale < 1.0 && video.rotation == 0 && !video.interlaced,
        }
    }

    /// 按 `speed` 倍速放的那一段用的出帧方式：只有帧率不同。
    pub(crate) fn at_speed(&self, speed: PlaybackSpeed) -> FramePlan {
        FramePlan {
            frame_rate: paced_frame_rate(self.source_rate, speed),
            ..self.clone()
        }
    }

    /// 进度条缩略图用的出帧方式：颜色、去隔行照旧，长边缩到 `long_edge` 像素（不放大，取偶数）。
    pub(crate) fn thumbnail(&self, long_edge: u32) -> FramePlan {
        let scale = (f64::from(long_edge) / f64::from(self.width().max(self.height()))).min(1.0);
        FramePlan {
            source: source(
                f64::from(self.width()) * scale,
                f64::from(self.height()) * scale,
                self.depth,
                self.color,
            ),
            ..self.clone()
        }
    }

    pub(crate) fn width(&self) -> u32 {
        self.source.width()
    }

    pub(crate) fn height(&self) -> u32 {
        self.source.height()
    }

    /// 一帧多长（平均的）。
    pub(crate) fn frame_length(&self) -> Duration {
        let (numerator, denominator) = self.frame_rate;
        Duration::from_secs_f64(f64::from(denominator) / f64::from(numerator))
    }

    /// 去隔行（只处理标了隔行的帧）→ 补上起点 → 太快的少出几帧 → 缩放并转成有限范围 → 文字字幕 → 写出每帧的时间 →
    /// 像素格式。跳转（`-ss`）以后 ffmpeg 的时间从 0 重新数，补上 `start` 才是片子里的时刻，字幕和每帧的时间都照它。
    /// 文字字幕放在缩放之后：按屏幕上的大小渲染，清楚也省事。
    fn stream_filter(
        &self,
        start: Duration,
        subtitle: Option<&SubtitleBurn>,
        scale: String,
    ) -> String {
        let (numerator, denominator) = self.frame_rate;
        let thinned =
            (self.frame_rate != self.source_rate).then(|| format!("fps={numerator}/{denominator}"));
        let text_subtitle = match subtitle {
            Some(SubtitleBurn::Text(file)) => Some(text_subtitle_filter(file)),
            Some(SubtitleBurn::Image { .. }) | None => None,
        };
        self.deinterlace_filter()
            .into_iter()
            .chain([format!("setpts=PTS+{}/TB", seconds(start))])
            .chain(thinned)
            .chain([scale])
            .chain(text_subtitle)
            .chain([
                frame_times::filter(),
                self.format_filter(),
                format!("settb={EVEN_FRAME_SECONDS},setpts=N"),
            ])
            .collect::<Vec<_>>()
            .join(",")
    }

    /// 单帧不看时间，也不烧字幕（拖动时的预览、右侧面板的静止画面）。
    fn still_filter(&self) -> String {
        self.deinterlace_filter()
            .into_iter()
            .chain([self.scale_filter(), self.format_filter()])
            .collect::<Vec<_>>()
            .join(",")
    }

    fn deinterlace_filter(&self) -> Option<String> {
        self.deinterlace
            .then(|| "bwdif=deint=interlaced".to_owned())
    }

    fn scale_filter(&self) -> String {
        format!(
            "scale={}:{}:out_range=tv:flags=bicubic+accurate_rnd",
            self.width(),
            self.height()
        )
    }

    /// 能在卡上缩就在卡上缩的滤镜。图片字幕要先在内存里叠上去，缩也得在内存里。
    fn card_scale_filter(
        &self,
        hwaccel: Option<&HardwareDecoder>,
        subtitle: Option<&SubtitleBurn>,
    ) -> Option<String> {
        if !self.shrinks_as_is || matches!(subtitle, Some(SubtitleBurn::Image { .. })) {
            return None;
        }
        hwaccel?.scale_filter(self.width(), self.height(), pixel_format(self.depth))
    }

    fn format_filter(&self) -> String {
        format!("format={}", pixel_format(self.depth))
    }
}

/// ffmpeg 里的名字。
pub(super) fn pixel_format(depth: SampleDepth) -> &'static str {
    match depth {
        SampleDepth::Eight => "nv12",
        SampleDepth::Sixteen => "p010le",
    }
}

/// 视频帧率 × 倍速超过 `MAX_FRAME_RATE` 时按 `MAX_FRAME_RATE` / 倍速出帧：两倍速放 60 帧的视频
/// 出 30 帧，屏幕上还是每秒 60 张。
fn paced_frame_rate((numerator, denominator): (u32, u32), speed: PlaybackSpeed) -> (u32, u32) {
    let percent = u32::from(speed.percent());
    let ceiling = MAX_FRAME_RATE * 100;
    if u64::from(numerator) * u64::from(percent) <= u64::from(ceiling) * u64::from(denominator) {
        return (numerator, denominator);
    }
    let divisor = greatest_common_divisor(ceiling, percent);
    (ceiling / divisor, percent / divisor)
}

fn greatest_common_divisor(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn source(width: f64, height: f64, depth: SampleDepth, color: VideoColor) -> tondo::VideoSource {
    tondo::VideoSource::new(even(width), even(height), depth, color_params(color, depth))
        .expect("取过偶数")
}

/// 取最近的偶数（4:2:0 的色度是一半宽高），至少 2。
fn even(value: f64) -> u32 {
    ((value / 2.0).round() as u32 * 2).max(2)
}

/// 从 `start` 起连续出帧（播放用）。`hwaccel` 是探测出能用的硬解（见 `hwaccel` 模块），
/// `subtitle` 是要烧进画面的字幕。
pub(crate) fn stream_command(
    path: &Path,
    plan: &FramePlan,
    start: Duration,
    hwaccel: Option<&HardwareDecoder>,
    subtitle: Option<&SubtitleBurn>,
) -> Command {
    let mut access = ToolAccess::reading(path);
    if let Some(SubtitleBurn::Text(subtitle)) = subtitle {
        access = access.and_reading(subtitle.to_path_buf());
    }
    if hwaccel.is_some() {
        access = access.with_gpu();
    }
    let mut command = base_command(&access);
    command.args(["-filter_threads", FILTER_THREADS]);
    let card_scale = plan.card_scale_filter(hwaccel, subtitle);
    match hwaccel {
        Some(decoder) => {
            command.args(decoder.input_arguments());
            if card_scale.is_some() {
                command.args(KEEP_FRAMES_ON_CARD);
            }
            command.args(["-threads", CARD_DECODER_THREADS]);
            command.env(CUDA_IN_PCI_ORDER.0, CUDA_IN_PCI_ORDER.1);
        }
        None => {
            command.args(["-threads", &cpu_decoder_threads().to_string()]);
        }
    }
    seek_and_input(&mut command, path, start);
    let scale = card_scale.unwrap_or_else(|| plan.scale_filter());
    let filter = plan.stream_filter(start, subtitle, scale);
    match subtitle {
        // 图片字幕是另一路流，要用滤镜图把它叠到画面上。
        Some(SubtitleBurn::Image { ordinal }) => {
            command
                .arg("-filter_complex")
                .arg(format!(
                    "[0:v:{}][0:s:{ordinal}]overlay=eof_action=pass,{filter}[picture]",
                    plan.video_ordinal
                ))
                .args(["-map", "[picture]"]);
        }
        Some(SubtitleBurn::Text(_)) | None => video_filter(&mut command, plan, filter),
    }
    output(&mut command, &["-r", &format!("1/{EVEN_FRAME_SECONDS}")]);
    command
}

/// CPU 解的时候给几个线程：每个线程手里都压着几帧没压缩的画面，4K 的一帧 25 MB，16 个线程光画面就快 1 GB；8 个解 4K 60 帧
/// 还有富余。
fn cpu_decoder_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| cores.get().min(8))
}

/// 只出 `position` 处的一帧（静止画面、拖动时的预览、进度条缩略图）。一帧用 CPU 解比初始化
/// 显卡还快。
pub(crate) fn still_command(
    path: &Path,
    plan: &FramePlan,
    position: Duration,
    decode: StillDecode,
) -> Command {
    let mut command = base_command(&ToolAccess::reading(path));
    command.args(["-threads", STILL_DECODER_THREADS]);
    match decode {
        StillDecode::KeyframesOnly => {
            command.args([
                "-skip_frame",
                "nokey",
                "-thread_type",
                "slice",
                "-noaccurate_seek",
            ]);
        }
        StillDecode::FirstAfterSeek => {
            command.arg("-noaccurate_seek");
        }
        StillDecode::Exact => {}
    }
    seek_and_input(&mut command, path, position);
    video_filter(&mut command, plan, plan.still_filter());
    output(&mut command, &["-frames:v", "1"]);
    command
}

fn base_command(access: &ToolAccess) -> Command {
    let mut command = tool_confinement::command("ffmpeg", access);
    command
        .kill_on_drop(true)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    command
}

/// `-ss` 放在 `-i` 前是输入端跳转：先按索引定位到关键帧，精确模式再解码丢弃到目标位置。
fn seek_and_input(command: &mut Command, path: &Path, position: Duration) {
    if position > Duration::ZERO {
        command.arg("-ss").arg(seconds(position));
    }
    command.arg("-i").arg(path);
}

fn seconds(position: Duration) -> String {
    format!("{:.3}", position.as_secs_f64())
}

fn video_filter(command: &mut Command, plan: &FramePlan, filter: String) {
    command
        .arg("-map")
        .arg(format!("0:v:{}", plan.video_ordinal))
        .arg("-vf")
        .arg(filter);
}

/// `limits` 是输出端选项（如只要一帧），必须写在输出目标之前，写在后面 ffmpeg 不认。
fn output(command: &mut Command, limits: &[&str]) {
    command
        .args(["-an", "-sn", "-dn"])
        .args(limits)
        .args(["-f", "rawvideo", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
}

/// 读下一帧；正好读完时是 `None`，读到半帧是错误。
pub(crate) async fn read_picture<R: AsyncRead + Unpin>(
    reader: &mut R,
    plan: &FramePlan,
) -> std::io::Result<Option<VideoPicture>> {
    let mut bytes = plan.source.buffer();
    let mut filled = 0;
    while filled < bytes.len() {
        let read = reader.read(&mut bytes[filled..]).await?;
        if read == 0 {
            if filled == 0 {
                return Ok(None);
            }
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        filled += read;
    }
    let frame = plan.source.frame(bytes).expect("正好读满一帧");
    Ok(Some(VideoPicture::new(frame)))
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;
