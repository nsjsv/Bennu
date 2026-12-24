//! 视频画面：解码器交来的 YUV 4:2:0（亮度一层、色度交错一层，8 位 nv12 或 16 位容器装 10 位的 p010），按
//! [`ColorParams`] 换成屏幕颜色。显卡那一路把两层原样传上去，在着色器里换算、缩放（`tondo-gpu` 的 `video.wgsl`），
//! CPU 一个像素都不转；CPU 画布按同一套公式在 CPU 上转（见 [`convert`]，这一帧第一次画成这么大时转一次）。
//!
//! HDR 的做法：PQ/HLG 先换成绝对亮度（尼特），BT.2020 原色换到 BT.709，再用 BT.2390 的高光压缩把片源的峰值压到
//! 普通视频的白（203 尼特，BT.2408）以内——暗部和中间调原样保留，只压亮部，最后按普通视频的 2.4 伽马编码。改公式时
//! `video.wgsl` 一起改。

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use crate::image::Image;
use crate::scene::SHARE;

#[path = "video_convert.rs"]
mod convert;

/// 普通视频的白对应多少尼特（BT.2408 参考白）。
pub const SDR_WHITE_NITS: f32 = 203.0;
/// HLG 的标称峰值。
pub const HLG_PEAK_NITS: f32 = 1000.0;
/// 提前转的一帧，每个线程分到这么久的活：到点之前转完就行，60 帧的视频一帧有 16 毫秒。分给越多线程越费：1080p 一帧一个
/// 线程算要 7.5 毫秒，分给 8 个加起来花 16 毫秒。
const UNHURRIED_SHARE: Duration = Duration::from_millis(6);
/// 普通视频显示时的伽马（BT.1886）。
const DISPLAY_GAMMA: f32 = 2.4;

/// 一个采样占几个字节：普通视频 8 位（nv12），HDR 用 16 位容器装 10 位（p010，值在高 10 位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleDepth {
    Eight,
    Sixteen,
}

impl SampleDepth {
    pub const ALL: [Self; 2] = [Self::Eight, Self::Sixteen];

    pub fn bytes(self) -> usize {
        match self {
            SampleDepth::Eight => 1,
            SampleDepth::Sixteen => 2,
        }
    }

    /// 原始采样值除以它得到 8 位等价码值（p010 的 10 位值左移了 6 位，10 位码值再除以 4）。
    pub fn code_divisor(self) -> f32 {
        match self {
            SampleDepth::Eight => 1.0,
            SampleDepth::Sixteen => 256.0,
        }
    }
}

/// YUV 怎么换成屏幕颜色，着色器的参数也是它（布局见 `video.wgsl`）。按片源的矩阵、传输、原色怎么算出来是应用的事
/// （应用认得片源的元数据）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorParams {
    /// R、G、B 三行：`[Y 系数, Cb 系数, Cr 系数, 0]`，作用在归一化后的 Y、Cb、Cr 上。
    pub rows: [[f32; 4]; 3],
    /// x：码值除数；y：传输（0 普通、1 PQ、2 HLG）；z：要不要从 BT.2020 换到 BT.709；w：片源最亮多少尼特（普通视频
    /// 用不到）。
    pub modes: [f32; 4],
}

impl ColorParams {
    /// 一个像素：原始采样值 → 按显示伽马编码的 RGB（0–1）。解码输出一律是有限范围（ffmpeg 的 `out_range=tv`），
    /// 这里按 16–235 / 16–240 展开。
    pub fn display_rgb(&self, y: f32, cb: f32, cr: f32) -> [f32; 3] {
        let divisor = self.modes[0];
        let luma = (y / divisor - 16.0) / 219.0;
        let blue = (cb / divisor - 128.0) / 224.0;
        let red = (cr / divisor - 128.0) / 224.0;
        let encoded = self
            .rows
            .map(|row| (row[0] * luma + row[1] * blue + row[2] * red).clamp(0.0, 1.0));
        let linear = match self.modes[1] as u32 {
            1 => tone_map(gamut(pq_nits(encoded), self.modes[2]), self.modes[3]),
            2 => tone_map(gamut(hlg_nits(encoded), self.modes[2]), self.modes[3]),
            // 普通视频原样显示；少见的 BT.2020 原色普通视频才需要先解伽马换原色。
            _ if self.modes[2] > 0.5 => gamut(encoded.map(|value| value.powf(DISPLAY_GAMMA)), 1.0),
            _ => return encoded,
        };
        linear.map(|value| value.clamp(0.0, 1.0).powf(1.0 / DISPLAY_GAMMA))
    }
}

/// PQ（SMPTE ST 2084）编码值 → 尼特。
pub fn pq_to_nits(encoded: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let power = encoded.max(0.0).powf(1.0 / M2);
    10000.0 * ((power - C1).max(0.0) / (C2 - C3 * power)).powf(1.0 / M1)
}

/// 尼特 → PQ 编码值。
pub fn nits_to_pq(nits: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let power = (nits / 10000.0).max(0.0).powf(M1);
    ((C1 + C2 * power) / (1.0 + C3 * power)).powf(M2)
}

fn pq_nits(encoded: [f32; 3]) -> [f32; 3] {
    encoded.map(pq_to_nits)
}

/// HLG：反 OETF 得场景光，再按 1000 尼特显示的系统伽马 1.2 做 OOTF。
fn hlg_nits(encoded: [f32; 3]) -> [f32; 3] {
    let scene = encoded.map(hlg_to_scene);
    let luminance = 0.2627 * scene[0] + 0.6780 * scene[1] + 0.0593 * scene[2];
    let gain = HLG_PEAK_NITS * luminance.max(0.0).powf(0.2);
    scene.map(|value| value * gain)
}

pub fn hlg_to_scene(encoded: f32) -> f32 {
    const A: f32 = 0.178_832_77;
    const B: f32 = 0.284_668_92;
    const C: f32 = 0.559_910_7;
    if encoded <= 0.5 {
        encoded * encoded / 3.0
    } else {
        (((encoded - C) / A).exp() + B) / 12.0
    }
}

/// 线性光从 BT.2020 换到 BT.709 的矩阵，一行一个通道。
const GAMUT: [[f32; 3]; 3] = [
    [1.6605, -0.5876, -0.0728],
    [-0.1246, 1.1329, -0.0083],
    [-0.0182, -0.1006, 1.1187],
];

/// 线性光的 BT.2020 → BT.709（`enabled` 为 0 时原样）。
fn gamut(rgb: [f32; 3], enabled: f32) -> [f32; 3] {
    if enabled < 0.5 {
        return rgb;
    }
    GAMUT.map(|row| row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2])
}

/// 按最亮的那个通道压：色相不变，压完不会有通道溢出。结果是相对普通视频白的线性值。
fn tone_map(nits: [f32; 3], source_peak: f32) -> [f32; 3] {
    let peak = nits[0].max(nits[1]).max(nits[2]);
    if peak <= 0.0 {
        return [0.0; 3];
    }
    let scale = compressed_nits(peak, source_peak) / peak / SDR_WHITE_NITS;
    nits.map(|value| value.max(0.0) * scale)
}

/// BT.2390 EETF：在 PQ 域里，膝点以下原样，以上用三次 Hermite 曲线把片源最亮的 `source_peak` 尼特压到
/// `SDR_WHITE_NITS`；片源本来就不比它亮的原样。
pub fn compressed_nits(nits: f32, source_peak: f32) -> f32 {
    let source_peak = nits_to_pq(source_peak);
    let normalized = (nits_to_pq(nits) / source_peak).min(1.0);
    let white = nits_to_pq(SDR_WHITE_NITS) / source_peak;
    let knee = 1.5 * white - 0.5;
    let compressed = if normalized <= knee {
        normalized
    } else {
        let t = (normalized - knee) / (1.0 - knee);
        let t2 = t * t;
        let t3 = t2 * t;
        (2.0 * t3 - 3.0 * t2 + 1.0) * knee
            + (t3 - 2.0 * t2 + t) * (1.0 - knee)
            + (-2.0 * t3 + 3.0 * t2) * white
    };
    pq_to_nits(compressed * source_peak)
}

/// 交进来的一帧和说的不一样：宽高不是偶数（4:2:0 的色度两两共用），或者字节数对不上。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoFrameError {
    OddSize { width: u32, height: u32 },
    WrongByteCount { expected: usize, got: usize },
}

impl std::fmt::Display for VideoFrameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OddSize { width, height } => {
                write!(
                    formatter,
                    "a 4:2:0 frame needs even sides, got {width}×{height}"
                )
            }
            Self::WrongByteCount { expected, got } => {
                write!(
                    formatter,
                    "the frame should have {expected} bytes, got {got}"
                )
            }
        }
    }
}

impl std::error::Error for VideoFrameError {}

static NEXT_FRAME: AtomicUsize = AtomicUsize::new(1);

/// 一路视频：它的每一帧多大、什么格式、颜色怎么换，画的那边上次画成多大，还有用完的缓冲（下一帧接着用）。克隆只是
/// 多一个引用。
#[derive(Clone)]
pub struct VideoSource {
    shared: Arc<SourceShared>,
}

struct SourceShared {
    width: u32,
    height: u32,
    depth: SampleDepth,
    color: ColorParams,
    /// CPU 画布上次把它画成多大：宽在高 32 位。0 是还没画过，或者现在是显卡在画。
    drawn: AtomicU64,
    /// CPU 上换颜色要的系数和表，第一次用时算。
    colors: OnceLock<convert::Colors>,
    spare: Spare,
    spare_pictures: Spare,
}

/// 用完的缓冲，最多留两块：下一帧在后台转的时候，上一帧界面可能还没放手。一帧十几兆，每帧现要的话系统要一页页地清零、
/// 映射，放视频时白花 CPU。
#[derive(Default)]
struct Spare(Mutex<Vec<Box<[u8]>>>);

const SPARE_BUFFERS: usize = 2;

impl Spare {
    /// 一块 `length` 字节的，里面是什么不一定。
    fn take(&self, length: usize) -> Box<[u8]> {
        let mut spare = self.lock();
        // 画的大小变了：留着的都用不上了。
        spare.retain(|buffer| buffer.len() == length);
        let kept = spare.pop();
        drop(spare);
        kept.unwrap_or_else(|| vec![0; length].into_boxed_slice())
    }

    fn put(&self, used: Box<[u8]>) {
        let mut spare = self.lock();
        if spare.len() < SPARE_BUFFERS {
            spare.push(used);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Box<[u8]>>> {
        self.0.lock().expect("拿放缓冲不会半路崩掉")
    }
}

impl VideoSource {
    pub fn new(
        width: u32,
        height: u32,
        depth: SampleDepth,
        color: ColorParams,
    ) -> Result<Self, VideoFrameError> {
        if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(VideoFrameError::OddSize { width, height });
        }
        Ok(Self {
            shared: Arc::new(SourceShared {
                width,
                height,
                depth,
                color,
                drawn: AtomicU64::new(0),
                colors: OnceLock::new(),
                spare: Spare::default(),
                spare_pictures: Spare::default(),
            }),
        })
    }

    pub fn width(&self) -> u32 {
        self.shared.width
    }

    pub fn height(&self) -> u32 {
        self.shared.height
    }

    /// 一帧多少字节。
    pub fn frame_bytes(&self) -> usize {
        frame_bytes(self.shared.width, self.shared.height, self.shared.depth)
    }

    /// 装下一帧用的缓冲，里面是什么不一定：装满了交给 [`Self::frame`]。
    pub fn buffer(&self) -> Box<[u8]> {
        self.shared.spare.take(self.frame_bytes())
    }

    /// `bytes` 是亮度一层（`width × height` 个采样）接着色度交错一层（一半宽、一半高，Cb、Cr 交替），每个采样
    /// `depth` 那么多字节，小端。
    pub fn frame(&self, bytes: Box<[u8]>) -> Result<VideoFrame, VideoFrameError> {
        let expected = self.frame_bytes();
        if bytes.len() != expected {
            return Err(VideoFrameError::WrongByteCount {
                expected,
                got: bytes.len(),
            });
        }
        Ok(VideoFrame {
            inner: Arc::new(Inner {
                identity: NEXT_FRAME.fetch_add(1, Ordering::Relaxed),
                source: self.clone(),
                bytes,
                scaled: Mutex::new(None),
            }),
        })
    }
}

impl std::fmt::Debug for VideoSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VideoSource")
            .field("width", &self.shared.width)
            .field("height", &self.shared.height)
            .field("depth", &self.shared.depth)
            .field("color", &self.shared.color)
            .finish()
    }
}

/// 一帧画面。克隆只是多一个引用；显卡那一路按 [`Self::identity`] 认、帧没了（[`VideoWatch`]）就放掉它的纹理。
#[derive(Clone)]
pub struct VideoFrame {
    inner: Arc<Inner>,
}

struct Inner {
    identity: usize,
    source: VideoSource,
    bytes: Box<[u8]>,
    /// CPU 画布才用：转好颜色、缩到要画的大小的那一张。
    scaled: Mutex<Option<Image>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let source = &self.source.shared;
        source.spare.put(std::mem::take(&mut self.bytes));
        let scaled = self
            .scaled
            .get_mut()
            .expect("转的时候没有别的线程在半路崩掉");
        if let Some(pixels) = scaled.take().and_then(Image::into_data) {
            source.spare_pictures.put(pixels);
        }
    }
}

/// 盯着一帧：帧还在不在（显卡那一路拿它决定什么时候放掉纹理）。
pub struct VideoWatch(Weak<Inner>);

impl VideoWatch {
    pub fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl VideoFrame {
    /// 单独一帧，不属于哪一路视频。`bytes` 见 [`VideoSource::frame`]。
    pub fn new(
        width: u32,
        height: u32,
        depth: SampleDepth,
        color: ColorParams,
        bytes: Vec<u8>,
    ) -> Result<Self, VideoFrameError> {
        VideoSource::new(width, height, depth, color)?.frame(bytes.into_boxed_slice())
    }

    pub fn width(&self) -> u32 {
        self.inner.source.shared.width
    }

    pub fn height(&self) -> u32 {
        self.inner.source.shared.height
    }

    pub fn depth(&self) -> SampleDepth {
        self.inner.source.shared.depth
    }

    pub fn color(&self) -> ColorParams {
        self.inner.source.shared.color
    }

    /// 这一帧的身份：每帧不一样，克隆的一样。
    pub fn identity(&self) -> usize {
        self.inner.identity
    }

    pub fn watch(&self) -> VideoWatch {
        VideoWatch(Arc::downgrade(&self.inner))
    }

    pub fn luma_bytes(&self) -> &[u8] {
        &self.inner.bytes[..self.luma_length()]
    }

    pub fn chroma_bytes(&self) -> &[u8] {
        &self.inner.bytes[self.luma_length()..]
    }

    fn luma_length(&self) -> usize {
        self.width() as usize * self.height() as usize * self.depth().bytes()
    }

    /// 在 CPU 上转好、缩到 `width × height`（物理像素）的那一张：大小没变就用转好的。CPU 画布这样画；显卡那一路
    /// 只在帧大过显卡允许的纹理时退到它。
    pub fn scaled(&self, width: u32, height: u32) -> Image {
        let drawn = u64::from(width) << 32 | u64::from(height);
        let source = &self.inner.source.shared;
        source.drawn.store(drawn, Ordering::Relaxed);
        self.converted(SHARE, width, height)
    }

    /// 照这一路视频上次画的大小先转好，画的时候只剩贴。要几毫秒到十几毫秒，在后台调；还没画过、显卡在画的
    /// 时候什么都不做。
    pub fn prepare(&self) {
        let drawn = self.inner.source.shared.drawn.load(Ordering::Relaxed);
        if drawn != 0 {
            self.converted(UNHURRIED_SHARE, (drawn >> 32) as u32, drawn as u32);
        }
    }

    /// 显卡直接拿去画了：这一路后面的帧不用在 CPU 上先转好。
    pub fn drawn_by_gpu(&self) {
        self.inner.source.shared.drawn.store(0, Ordering::Relaxed);
    }

    fn converted(&self, share: Duration, width: u32, height: u32) -> Image {
        let mut scaled = self
            .inner
            .scaled
            .lock()
            .expect("转的时候没有别的线程在半路崩掉");
        match &*scaled {
            Some(image) if (image.width(), image.height()) == (width, height) => image.clone(),
            _ => {
                let pixels = width as usize * height as usize * 4;
                let mut pixels = self.inner.source.shared.spare_pictures.take(pixels);
                let source = &self.inner.source.shared;
                let colors = source
                    .colors
                    .get_or_init(|| convert::Colors::of(source.color));
                convert::on_screen(self, colors, share, (width, height), &mut pixels);
                let image = Image::opaque(width, height, pixels);
                *scaled = Some(image.clone());
                image
            }
        }
    }
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VideoFrame")
            .field("identity", &self.inner.identity)
            .field("source", &self.inner.source)
            .finish()
    }
}

/// 一帧 4:2:0 画面的字节数。
pub fn frame_bytes(width: u32, height: u32, depth: SampleDepth) -> usize {
    width as usize * height as usize * 3 / 2 * depth.bytes()
}

#[cfg(test)]
#[path = "video_tests.rs"]
mod tests;
