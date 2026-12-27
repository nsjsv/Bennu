//! 主程序和 `bennu-decoder` 之间的消息。控制消息是 JSON，一条一个 SEQPACKET 数据报；文件和像素走跟着
//! 消息的 fd（见 `transport`）。worker 发来的一切主程序都当不可信输入校验，这里的类型只管形状。

use serde::{Deserialize, Serialize};

/// 两边不一致（升级后没重启 Bennu）时 worker 的 `Hello` 对不上，主程序报错而不是猜着解。
pub const PROTOCOL_VERSION: u32 = 1;

/// 同时在整图解码的图最多占这么多内存（主程序按它发 `MemoryGranted`）。worker 也按它选解法：
/// 整图超过它、又要缩小的 PNG 改成逐行读。
pub const WHOLE_DECODE_BUDGET_BYTES: u64 = 64 << 20;

/// worker 启动后先发 `Hello`；之后每条请求恰好换来一条 `Reply`，中间可以夹着 `NeedMemory`、
/// `NeedFont`、`NeedFallbackFont`、`Frame`。
#[derive(Debug, Serialize, Deserialize)]
pub enum WorkerMessage {
    Hello {
        protocol: u32,
    },
    /// 整图解码前要这么多内存预算，阻塞等 `ParentMessage::MemoryGranted`。
    NeedMemory {
        bytes: u64,
    },
    /// SVG 里的文字要字体：主程序回 `FontFile`（带只读 fd）或 `NoFont`。
    NeedFont(FontQuery),
    NeedFallbackFont {
        ch: char,
    },
    /// 动图的一帧，带一个像素 memfd；主程序回 `FrameTaken` 后才发下一帧。
    Frame(FrameInfo),
    Reply(Reply),
    /// panic 了，马上就要退出：主程序把它记进这次失败的原因。尽力而为（堆坏了可能发不出来）。
    Panicked(String),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ParentMessage {
    /// 带源文件 fd（`BuildTiles` 另带切块文件 fd）。
    Request(Request),
    MemoryGranted,
    /// 带一个字体文件的只读 fd；`face_index` 是文件里第几套字形（.ttc）。
    FontFile {
        face_index: u32,
    },
    NoFont,
    FrameTaken,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    ImageProbe {
        kind: RasterSource,
    },
    DecodeImage {
        kind: RasterSource,
        bound: DecodeBound,
    },
    /// `extension` 只用来给内置解码器不认的格式起名字（「RAW (CR2)」）。
    ImageFacts {
        kind: RasterSource,
        extension: Option<String>,
    },
    /// 第二个 fd 是主程序建好、已定好大小的切块文件，worker 只往里写。
    BuildTiles,
    AnimationTiming,
    /// 从 `start_us` 起逐帧解；每发一帧等主程序回 `FrameTaken`。
    AnimationFrames {
        start_us: u64,
    },
    /// SVG 的大小，看完就完。
    SvgProbe,
    /// 一次性的 SVG 缩略图：按最长边渲染（小图也放大，矢量不会糊）。
    SvgThumbnail {
        max_edge: u32,
    },
    /// 打开 SVG 会话：解析一次留着，之后只收 `SvgRender`。会话随主程序丢掉这个 worker 结束。
    SvgOpen,
    SvgRender(SvgRender),
    /// 字体文件的样张：worker 用这个字体排好几行样字，画成 `width` 像素宽的黑色字迹（透明底）。
    FontSpecimen {
        width: u32,
    },
    SqliteTables,
    SqliteTable {
        name: String,
    },
    SqliteSql {
        sql: String,
    },
    /// 格式转换要的整张原图：保留色深，已按 EXIF 方向转正。
    ConversionSource,
    /// 转换时要带进输出的 EXIF、ICC。和像素分开要：交给 ffmpeg 转的格式也带。
    PhotoMetadata,
    /// 交出去的照片要去掉拍摄地点：EXIF 里有 GPS 就给去掉以后的 EXIF。
    ExifWithoutLocation,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    ImageProbe(ImageProbe),
    /// 带像素 memfd。
    Decoded(DecodedInfo),
    /// 内置解码器不认得这个格式：主程序改用 ffmpeg。`unsupported`：认得格式但不支持这种写法时
    /// 内置解码器的原话，ffmpeg 也不行就报它。
    NotBuiltin {
        unsupported: Option<String>,
    },
    ImageFacts(ImageFacts),
    /// `None`：这个格式或写法不能逐行读，停在屏幕大小那张。
    TilesBuilt(Option<TilesInfo>),
    AnimationTiming(AnimationTiming),
    FramesEnd,
    /// 回 `SvgProbe` 和 `SvgOpen`。
    SvgInfo(SvgInfo),
    /// 回 `SvgThumbnail` 和 `SvgRender`，带像素 memfd。
    SvgRendered(PixelSize),
    /// 回 `FontSpecimen`，带像素 memfd（`pixels` 那么大的 RGBA）。
    FontSpecimen {
        facts: FontFacts,
        pixels: PixelSize,
    },
    SqliteTables(Vec<SqliteTableSummary>),
    SqliteRows(SqliteRows),
    /// 带像素 memfd。
    ConversionSource(ConversionInfo),
    PhotoMetadata(PhotoMetadataBytes),
    ExifWithoutLocation(ExifWithoutLocation),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RasterSource {
    /// 普通像素图。
    Picture,
    /// 相机 RAW，画的是里面自带的预览图。
    CameraRaw,
}

/// 解出来的像素最多这么大（只缩不放，保持比例）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodeBound {
    max_width: u32,
    max_height: u32,
}

impl DecodeBound {
    pub const FULL: Self = Self {
        max_width: u32::MAX,
        max_height: u32::MAX,
    };

    pub fn within(max_width: u32, max_height: u32) -> Self {
        Self {
            max_width: max_width.max(1),
            max_height: max_height.max(1),
        }
    }

    /// `width`×`height` 放进这个框后的大小。
    pub fn fit(self, width: u32, height: u32) -> (u32, u32) {
        if width <= self.max_width && height <= self.max_height {
            return (width, height);
        }
        let scale = (f64::from(self.max_width) / f64::from(width))
            .min(f64::from(self.max_height) / f64::from(height));
        (
            ((f64::from(width) * scale).round() as u32).clamp(1, self.max_width),
            ((f64::from(height) * scale).round() as u32).clamp(1, self.max_height),
        )
    }

    pub fn contains(self, width: u32, height: u32) -> bool {
        width <= self.max_width && height <= self.max_height
    }

    pub fn max_width(self) -> u32 {
        self.max_width
    }

    pub fn max_height(self) -> u32 {
        self.max_height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageProbe {
    /// 转正后的原图大小。
    pub width: u32,
    pub height: u32,
    /// GIF 有第二帧、WebP 有动画位、APNG 帧数 > 1。
    pub animated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

impl PixelSize {
    /// RGBA8 的字节数；溢出 `usize` 的尺寸不合法。
    pub fn rgba_bytes(self) -> Option<usize> {
        usize::try_from(self.width)
            .ok()?
            .checked_mul(usize::try_from(self.height).ok()?)?
            .checked_mul(4)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedInfo {
    /// memfd 里的 RGBA 像素有多大（不超过请求的界限）。
    pub pixels: PixelSize,
    /// 转正后的原图大小（1:1 显示、图片信息用）。
    pub width: u32,
    pub height: u32,
    /// 有没有半透明像素：有才在底下垫棋盘格。
    pub has_alpha: bool,
}

/// 图片信息层要的事实。读不到的项留空。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageFacts {
    /// 格式名（JPEG、PNG……；内置解码器不认的用后缀，相机 RAW 是「RAW (CR2)」）。
    pub format: Option<String>,
    pub bits_per_channel: Option<u8>,
    /// 内嵌颜色配置文件的名字（Display P3、Adobe RGB……）。
    pub color_profile: Option<String>,
    /// 相机型号（厂商名重复的去掉）。
    pub camera: Option<String>,
    pub lens: Option<String>,
    /// 拍摄时间，`2024-05-01 12:34:56`。
    pub taken_at: Option<String>,
    pub focal_length_mm: Option<f32>,
    pub focal_length_35mm: Option<u32>,
    pub f_number: Option<f32>,
    /// 曝光时间，秒的分数（分子，分母）。
    pub exposure: Option<(u32, u32)>,
    pub iso: Option<u32>,
    /// 纬度、经度（度；南纬、西经为负）。
    pub location: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TilesInfo {
    /// 按文件里存的方向的原图大小。
    pub stored: PixelSize,
    /// EXIF 方向值（1–8）。
    pub orientation: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimationTiming {
    /// 画布大小（每一帧都合成到这么大）。
    pub canvas: PixelSize,
    /// 播一遍多久；`None`：帧太多数不完，按未知时长播。
    pub duration_ms: Option<u64>,
    /// 两帧以上才算动图；只有一帧按静态图显示。
    pub animated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameInfo {
    /// 这一帧从播放开始多久后出现、显示多久（微秒，已按最短间隔钳过）。
    pub position_us: u64,
    pub delay_us: u64,
    pub pixels: PixelSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SvgInfo {
    pub width: f32,
    pub height: f32,
    /// 根元素写了绝对的宽高（不是百分比、auto）：1:1 才有意义。
    pub has_intrinsic_size: bool,
}

impl SvgInfo {
    /// 当作像素图时的宽高（四舍五入、至少 1）：尺寸显示、窗口大小、缩略图档里记的原图尺寸。
    pub fn rounded_size(&self) -> PixelSize {
        PixelSize {
            width: self.width.round().max(1.0) as u32,
            height: self.height.round().max(1.0) as u32,
        }
    }
}

/// 把 SVG 的 `view`（SVG 坐标）画进 `pixels` 大小的像素。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SvgRender {
    pub view: SvgView,
    pub pixels: PixelSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SvgView {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FontFamily {
    Named(String),
    Serif,
    SansSerif,
    Cursive,
    Fantasy,
    Monospace,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FontQuery {
    pub families: Vec<FontFamily>,
    pub weight: u16,
    /// 0 正常、1 斜体、2 伪斜体。
    pub style: u8,
    /// 1（最窄）到 9（最宽），5 正常。
    pub stretch: u8,
}

/// 样张最宽、最高多少像素：主程序按它要，也按它验 worker 交回的大小。
pub const FONT_SPECIMEN_MAX_WIDTH: u32 = 4096;
pub const FONT_SPECIMEN_MAX_HEIGHT: u32 = 8192;
/// 字体里的名字（族名、版本……）是字体文件作者写的，比这长的截断。
pub const FONT_TEXT_MAX_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FontOutlines {
    TrueType,
    /// OpenType 的 PostScript 轮廓（CFF、CFF2）。
    Cff,
    Unknown,
}

/// 字体信息层要的事实。名字读不到的项留空。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontFacts {
    pub family: String,
    /// 字重字形这一档的名字（Regular、Bold Italic……）。
    pub style: Option<String>,
    pub full_name: Option<String>,
    pub version: Option<String>,
    pub glyph_count: u16,
    pub outlines: FontOutlines,
    pub variable: bool,
    pub monospaced: bool,
    /// 字体集合（.ttc）里有几套字形；单个字体是 1。
    pub faces: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqliteTableSummary {
    pub name: String,
    /// 数不出来的没有：表坏了，或者是没装的扩展建的。
    pub row_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqliteRows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<SqliteCell>>,
    /// 超过行数上限，后面的没读。
    pub truncated: bool,
}

/// BLOB 只给长度（显示成 `<BLOB n bytes>`），不把字节交回主程序。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SqliteCell {
    Null,
    Integer(i64),
    /// JSON 表示不了 inf，按位传。
    Real(#[serde(with = "f64_bits")] f64),
    Text(String),
    Blob(u64),
}

mod f64_bits {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(value.to_bits())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        u64::deserialize(deserializer).map(f64::from_bits)
    }
}

/// 格式转换用的原图：保留色深，已按 EXIF 方向转正。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversionInfo {
    pub layout: PixelLayout,
    pub pixels: PixelSize,
}

impl ConversionInfo {
    /// 像素 memfd 该有多大；乘法溢出就是 `None`。
    pub fn pixel_bytes(&self) -> Option<u64> {
        u64::from(self.pixels.width)
            .checked_mul(u64::from(self.pixels.height))?
            .checked_mul(self.layout.bytes_per_pixel() as u64)
    }
}

/// 要带进转换输出的照片信息。主程序把它们当不透明的字节原样嵌进自己编码的输出，不解析。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoMetadataBytes {
    /// 转正后改写过的 EXIF（方向写成「正常」，去掉了尺寸、厂商私有数据和内嵌缩略图）。
    pub exif: Option<Vec<u8>>,
    /// RGB 颜色配置文件（CMYK、灰度源解出来已经是 RGB，它们的配置文件不带）。
    pub icc: Option<Vec<u8>>,
}

/// 照片的 EXIF 去掉拍摄地点以后。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExifWithoutLocation {
    /// 本来就没有拍摄地点：原文件就能交出去。
    NoLocation,
    /// 去掉 GPS 以后的 EXIF：别的字段、方向都照旧（像素不动），厂商私有数据和内嵌缩略图不带。
    Rewritten(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelLayout {
    L8,
    La8,
    Rgb8,
    Rgba8,
    L16,
    La16,
    Rgb16,
    Rgba16,
    Rgb32F,
    Rgba32F,
}

impl PixelLayout {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::L8 => 1,
            Self::La8 | Self::L16 => 2,
            Self::Rgb8 => 3,
            Self::Rgba8 | Self::La16 => 4,
            Self::Rgb16 => 6,
            Self::Rgba16 => 8,
            Self::Rgb32F => 12,
            Self::Rgba32F => 16,
        }
    }
}
