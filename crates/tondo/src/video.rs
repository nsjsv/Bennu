//! 视频画面：解码器交来的 YUV 4:2:0（亮度一层、色度交错一层，8 位 nv12 或 16 位容器装 10 位的 p010），按
//! [`ColorParams`] 换成屏幕颜色。显卡那一路把两层原样传上去，在着色器里换算、缩放（`tondo-gpu` 的 `video.wgsl`），
//! CPU 一个像素都不转；CPU 画布按同一套公式在 CPU 上转（这一帧第一次画时转一次，按要画的大小缩一次）。
//!
//! HDR 的做法：PQ/HLG 先换成绝对亮度（尼特），BT.2020 原色换到 BT.709，再用 BT.2390 的高光压缩把母带峰值压到
//! 普通视频的白（203 尼特，BT.2408）以内——暗部和中间调原样保留，只压亮部，最后按普通视频的 2.4 伽马编码。改公式时
//! `video.wgsl` 一起改。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::image::Image;

/// 普通视频的白对应多少尼特（BT.2408 参考白）。
pub const SDR_WHITE_NITS: f32 = 203.0;
/// 没有母带元数据时按这个峰值压缩（HDR10 母带和 HLG 标称峰值都常是 1000 尼特）。
pub const HDR_SOURCE_PEAK_NITS: f32 = 1000.0;
/// 普通视频显示时的伽马（BT.1886）。
const DISPLAY_GAMMA: f32 = 2.4;

/// 一个采样占几个字节：普通视频 8 位（nv12），HDR 用 16 位容器装 10 位（p010，值在高 10 位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleDepth {
    Eight,
    Sixteen,
}

impl SampleDepth {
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
    /// x：码值除数；y：传输（0 普通、1 PQ、2 HLG）；z：要不要从 BT.2020 换到 BT.709。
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
            1 => tone_map(gamut(pq_nits(encoded), self.modes[2])),
            2 => tone_map(gamut(hlg_nits(encoded), self.modes[2])),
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
    let gain = HDR_SOURCE_PEAK_NITS * luminance.max(0.0).powf(0.2);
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

/// 线性光的 BT.2020 → BT.709（`enabled` 为 0 时原样）。
fn gamut(rgb: [f32; 3], enabled: f32) -> [f32; 3] {
    if enabled < 0.5 {
        return rgb;
    }
    let [r, g, b] = rgb;
    [
        1.6605 * r - 0.5876 * g - 0.0728 * b,
        -0.1246 * r + 1.1329 * g - 0.0083 * b,
        -0.0182 * r - 0.1006 * g + 1.1187 * b,
    ]
}

/// 按最亮的那个通道压：色相不变，压完不会有通道溢出。结果是相对普通视频白的线性值。
fn tone_map(nits: [f32; 3]) -> [f32; 3] {
    let peak = nits[0].max(nits[1]).max(nits[2]);
    if peak <= 0.0 {
        return [0.0; 3];
    }
    let scale = compressed_nits(peak) / peak / SDR_WHITE_NITS;
    nits.map(|value| value.max(0.0) * scale)
}

/// BT.2390 EETF：在 PQ 域里，膝点以下原样，以上用三次 Hermite 曲线把 `HDR_SOURCE_PEAK_NITS` 压到 `SDR_WHITE_NITS`。
pub fn compressed_nits(nits: f32) -> f32 {
    let source_peak = nits_to_pq(HDR_SOURCE_PEAK_NITS);
    let normalized = (nits_to_pq(nits) / source_peak).min(1.0);
    let white = nits_to_pq(SDR_WHITE_NITS) / source_peak;
    let knee = 1.5 * white - 0.5;
    let compressed = if normalized < knee {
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

/// 一帧画面。克隆只是多一个引用；显卡那一路按 [`Self::identity`] 认、帧没了（[`VideoWatch`]）就放掉它的纹理。
#[derive(Clone)]
pub struct VideoFrame {
    inner: Arc<Inner>,
}

struct Inner {
    identity: usize,
    width: u32,
    height: u32,
    depth: SampleDepth,
    color: ColorParams,
    bytes: Vec<u8>,
    /// CPU 画布才用：转好的整帧，和缩到上次画的大小的那一张。
    rgba: OnceLock<Image>,
    scaled: Mutex<Option<Image>>,
}

/// 盯着一帧：帧还在不在（显卡那一路拿它决定什么时候放掉纹理）。
pub struct VideoWatch(Weak<Inner>);

impl VideoWatch {
    pub fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl VideoFrame {
    /// `bytes` 是亮度一层（`width × height` 个采样）接着色度交错一层（一半宽、一半高，Cb、Cr 交替），每个采样
    /// `depth` 那么多字节，小端。
    pub fn new(
        width: u32,
        height: u32,
        depth: SampleDepth,
        color: ColorParams,
        bytes: Vec<u8>,
    ) -> Result<Self, VideoFrameError> {
        if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(VideoFrameError::OddSize { width, height });
        }
        let expected = frame_bytes(width, height, depth);
        if bytes.len() != expected {
            return Err(VideoFrameError::WrongByteCount {
                expected,
                got: bytes.len(),
            });
        }
        Ok(Self {
            inner: Arc::new(Inner {
                identity: NEXT_FRAME.fetch_add(1, Ordering::Relaxed),
                width,
                height,
                depth,
                color,
                bytes,
                rgba: OnceLock::new(),
                scaled: Mutex::new(None),
            }),
        })
    }

    pub fn width(&self) -> u32 {
        self.inner.width
    }

    pub fn height(&self) -> u32 {
        self.inner.height
    }

    pub fn depth(&self) -> SampleDepth {
        self.inner.depth
    }

    pub fn color(&self) -> ColorParams {
        self.inner.color
    }

    /// 这一帧的身份：每帧不一样，克隆的一样。
    pub fn identity(&self) -> usize {
        self.inner.identity
    }

    pub fn watch(&self) -> VideoWatch {
        VideoWatch(Arc::downgrade(&self.inner))
    }

    pub fn luma_bytes(&self) -> &[u8] {
        let luma =
            self.inner.width as usize * self.inner.height as usize * self.inner.depth.bytes();
        &self.inner.bytes[..luma]
    }

    pub fn chroma_bytes(&self) -> &[u8] {
        let luma =
            self.inner.width as usize * self.inner.height as usize * self.inner.depth.bytes();
        &self.inner.bytes[luma..]
    }

    /// 在 CPU 上按同一套公式换成的整帧（第一次要时转，之后留着）：颜色（含 HDR 压缩）和显卡画出来的一样。
    pub fn rgba(&self) -> &Image {
        self.inner.rgba.get_or_init(|| {
            Image::from_rgba(self.inner.width, self.inner.height, self.rgba_bytes())
                .expect("一个像素四个字节，按宽高排的")
        })
    }

    /// 在 CPU 上转好、缩到 `width × height`（物理像素）的那一张：大小没变就用上次缩好的。CPU 画布这样画；显卡那一路
    /// 只在帧大过显卡允许的纹理时退到它。
    pub fn scaled(&self, width: u32, height: u32) -> Image {
        let mut scaled = self
            .inner
            .scaled
            .lock()
            .expect("缩图时没有别的线程在半路崩掉");
        match &*scaled {
            Some(image) if (image.width(), image.height()) == (width, height) => image.clone(),
            _ => {
                let image = self.rgba().scaled(width, height);
                *scaled = Some(image.clone());
                image
            }
        }
    }

    /// 逐像素按 [`ColorParams::display_rgb`] 转成不预乘的 RGBA 字节；色度一块 2×2 共用（不插值）。每次调都重新转：
    /// 要留着的用 [`Self::rgba`]。
    pub fn rgba_bytes(&self) -> Vec<u8> {
        let (width, height) = (self.inner.width as usize, self.inner.height as usize);
        let depth = self.inner.depth;
        let sample = |bytes: &[u8], index: usize| -> f32 {
            match depth {
                SampleDepth::Eight => f32::from(bytes[index]),
                SampleDepth::Sixteen => {
                    f32::from(u16::from_le_bytes([bytes[index * 2], bytes[index * 2 + 1]]))
                }
            }
        };
        let (luma, chroma) = (self.luma_bytes(), self.chroma_bytes());
        let params = self.inner.color;
        let mut rgba = Vec::with_capacity(width * height * 4);
        for row in 0..height {
            for column in 0..width {
                let chroma_index = (row / 2) * width + (column / 2) * 2;
                let rgb = params.display_rgb(
                    sample(luma, row * width + column),
                    sample(chroma, chroma_index),
                    sample(chroma, chroma_index + 1),
                );
                rgba.extend(rgb.map(|channel| (channel * 255.0).round() as u8));
                rgba.push(u8::MAX);
            }
        }
        rgba
    }
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VideoFrame")
            .field("identity", &self.inner.identity)
            .field("width", &self.inner.width)
            .field("height", &self.inner.height)
            .field("depth", &self.inner.depth)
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
