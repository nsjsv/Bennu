//! 给主程序用的解码接口：把文件交给 worker，校验它交回来的东西，内置解码器不认的再交给 ffmpeg。

use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

use bytes::Bytes;

use crate::ffmpeg_still;
use crate::pixels::SharedPixels;
use crate::pool::DecoderPool;
use crate::pool::Lease;
use crate::protocol::{
    AnimationTiming, DecodeBound, DecodedInfo, ImageFacts, ImageProbe, ParentMessage, PixelSize,
    RasterSource, Reply, Request, SvgInfo, SvgRender, SvgView, TilesInfo, WorkerMessage,
};
use crate::tile_layout::tiles_file_bytes;
use crate::transport::Received;
use crate::{DecodeError, SourceFile};

/// RGBA8 像素。worker 交回的直接引用它封死的 memfd，ffmpeg 交回的是普通内存；复制只加引用计数。
#[derive(Clone)]
pub struct RgbaPixels {
    size: PixelSize,
    bytes: Bytes,
}

impl RgbaPixels {
    pub(crate) fn from_shared(shared: SharedPixels) -> Self {
        Self {
            size: shared.size(),
            bytes: shared.into_bytes(),
        }
    }

    /// 字节数必须够 `size`；多出来的丢掉。
    pub fn from_vec(size: PixelSize, mut bytes: Vec<u8>) -> Option<Self> {
        let needed = size.rgba_bytes().filter(|needed| *needed > 0)?;
        if bytes.len() < needed {
            return None;
        }
        bytes.truncate(needed);
        Some(Self {
            size,
            bytes: Bytes::from(bytes),
        })
    }

    pub fn size(&self) -> PixelSize {
        self.size
    }

    pub fn width(&self) -> u32 {
        self.size.width
    }

    pub fn height(&self) -> u32 {
        self.size.height
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// 交给界面库当图片句柄的字节，不拷贝。
    pub fn into_bytes(self) -> Bytes {
        self.bytes
    }

    pub fn has_transparent_pixel(&self) -> bool {
        self.bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] < u8::MAX)
    }
}

impl std::fmt::Debug for RgbaPixels {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RgbaPixels")
            .field("size", &self.size)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    /// 转正后的像素，不超过要求的大小。
    pub pixels: RgbaPixels,
    /// 转正后的原图大小（1:1 显示、图片信息用）。
    pub width: u32,
    pub height: u32,
    /// 有没有半透明像素：有才在底下垫棋盘格。
    pub has_alpha: bool,
}

/// worker 的结论：做完了，或者内置解码器不认得、要改用 ffmpeg。
#[derive(Debug)]
pub enum BuiltinOutcome<T> {
    Done(T),
    /// `unsupported`：认得格式但不支持这种写法时内置解码器的原话，ffmpeg 也不行就报它。
    NeedsFfmpeg {
        unsupported: Option<String>,
    },
}

impl DecoderPool {
    pub async fn probe_image(
        &self,
        source: &SourceFile,
        kind: RasterSource,
    ) -> Result<BuiltinOutcome<ImageProbe>, DecodeError> {
        let received = self
            .request(Request::ImageProbe { kind }, &[source.as_fd()])
            .await?;
        match no_fds(received)? {
            Reply::ImageProbe(probe) => Ok(BuiltinOutcome::Done(probe)),
            Reply::NotBuiltin { unsupported } => Ok(BuiltinOutcome::NeedsFfmpeg { unsupported }),
            other => Err(unexpected(other)),
        }
    }

    pub async fn decode_image(
        &self,
        source: &SourceFile,
        kind: RasterSource,
        bound: DecodeBound,
    ) -> Result<BuiltinOutcome<DecodedImage>, DecodeError> {
        let received = self
            .request(Request::DecodeImage { kind, bound }, &[source.as_fd()])
            .await?;
        match received.message {
            Reply::Decoded(info) => {
                let pixels = single_pixel_memfd(received.fds, info.pixels)?;
                checked_decoded(info, pixels, bound).map(BuiltinOutcome::Done)
            }
            Reply::NotBuiltin { unsupported } if received.fds.is_empty() => {
                Ok(BuiltinOutcome::NeedsFfmpeg { unsupported })
            }
            Reply::Failed(message) => Err(DecodeError::Failed(message)),
            other => Err(unexpected(other)),
        }
    }

    pub async fn image_facts(
        &self,
        source: &SourceFile,
        kind: RasterSource,
        extension: Option<&str>,
    ) -> Result<ImageFacts, DecodeError> {
        let request = Request::ImageFacts {
            kind,
            extension: extension.map(str::to_owned),
        };
        match no_fds(self.request(request, &[source.as_fd()]).await?)? {
            Reply::ImageFacts(facts) => Ok(facts),
            other => Err(unexpected(other)),
        }
    }

    /// 读一遍原图写进 `tiles`（调用方已按 `tiles_file_bytes(转正后的大小)` 定好大小）。`None`：这个
    /// 格式或写法不能逐行读。交回的存储方向大小必须和 `upright` 只差一个对调，否则文件布局对不上。
    ///
    /// 切块文件是 worker 唯一能写的东西：写之前把这个 worker 的文件大小上限压到正好这个文件那么大，写出界
    /// 的那一下内核就杀掉它（不然被攻破的 worker 能把它撑到上 GB）；写完再看一眼文件真有多大。这个 worker
    /// 用完不还回池里（上限调不回去了），丢掉 lease 就杀掉。
    pub async fn build_tiles(
        &self,
        source: &SourceFile,
        tiles: &File,
        upright: PixelSize,
    ) -> Result<Option<TilesInfo>, DecodeError> {
        let expected_bytes = tiles_file_bytes(upright);
        let mut lease = self.lease().await?;
        lease.limit_written_file_size(expected_bytes)?;
        let received = lease
            .exchange(Request::BuildTiles, &[source.as_fd(), tiles.as_fd()])
            .await?;
        drop(lease);
        let written_bytes = tiles
            .metadata()
            .map_err(|error| DecodeError::Failed(error.to_string()))?
            .len();
        if written_bytes != expected_bytes {
            return Err(DecodeError::Protocol(
                "the tiles file does not have the size it was given".to_owned(),
            ));
        }
        match no_fds(received)? {
            Reply::TilesBuilt(None) => Ok(None),
            Reply::TilesBuilt(Some(info)) => {
                let stored = info.stored;
                let matches = (stored.width, stored.height) == (upright.width, upright.height)
                    || (stored.width, stored.height) == (upright.height, upright.width);
                if !matches || tiles_file_bytes(stored) != tiles_file_bytes(upright) {
                    return Err(DecodeError::Protocol(
                        "tiles do not match the picture size".to_owned(),
                    ));
                }
                if !(1..=8).contains(&info.orientation) {
                    return Err(DecodeError::Protocol("invalid orientation".to_owned()));
                }
                Ok(Some(info))
            }
            other => Err(unexpected(other)),
        }
    }

    pub async fn svg_info(&self, source: &SourceFile) -> Result<SvgInfo, DecodeError> {
        match no_fds(self.request(Request::SvgProbe, &[source.as_fd()]).await?)? {
            Reply::SvgInfo(info) => checked_svg_info(info),
            other => Err(unexpected(other)),
        }
    }

    /// 整张按最长边 `max_edge` 画（小图也放大）。
    pub async fn svg_thumbnail(
        &self,
        source: &SourceFile,
        max_edge: u32,
    ) -> Result<RgbaPixels, DecodeError> {
        let received = self
            .request(Request::SvgThumbnail { max_edge }, &[source.as_fd()])
            .await?;
        match received.message {
            Reply::SvgRendered(size) => {
                if size.width.max(size.height) > max_edge.max(1) {
                    return Err(DecodeError::Protocol(
                        "SVG thumbnail is too large".to_owned(),
                    ));
                }
                single_pixel_memfd(received.fds, size).map(RgbaPixels::from_shared)
            }
            other => Err(unexpected(other)),
        }
    }

    /// 动图的画布、时长、是不是真有两帧以上。
    pub async fn animation_timing(
        &self,
        source: &SourceFile,
    ) -> Result<AnimationTiming, DecodeError> {
        match no_fds(
            self.request(Request::AnimationTiming, &[source.as_fd()])
                .await?,
        )? {
            Reply::AnimationTiming(timing) if timing.canvas.rgba_bytes().is_some() => Ok(timing),
            other => Err(unexpected(other)),
        }
    }

    /// 从 `start` 起逐帧解。丢掉返回的流就停（那个 worker 跟着杀掉）。
    pub async fn animation_frames(
        &self,
        source: &SourceFile,
        start: std::time::Duration,
    ) -> Result<AnimationFrames, DecodeError> {
        let mut lease = self.lease().await?;
        let request = Request::AnimationFrames {
            start_us: start.as_micros() as u64,
        };
        lease
            .send(&ParentMessage::Request(request), &[source.as_fd()])
            .await?;
        Ok(AnimationFrames { lease: Some(lease) })
    }

    /// 打开一个 SVG 会话：解析一次，之后按要的区域渲染。会话丢掉时那个 worker 一起杀掉。
    pub async fn open_svg(&self, source: &SourceFile) -> Result<SvgSession, DecodeError> {
        let mut lease = self.lease().await?;
        lease
            .send(&ParentMessage::Request(Request::SvgOpen), &[source.as_fd()])
            .await?;
        let info = match reply_of(lease.next().await?)? {
            Received {
                message: Reply::SvgInfo(info),
                fds,
            } if fds.is_empty() => checked_svg_info(info)?,
            Received { message, .. } => return Err(unexpected(message)),
        };
        Ok(SvgSession { lease, info })
    }

    /// 按路径读图片信息（后缀给内置解码器不认的格式起名字）。
    pub async fn picture_facts(
        &self,
        path: &Path,
        kind: RasterSource,
    ) -> Result<ImageFacts, DecodeError> {
        let source = open(path)?;
        let extension = path.extension().and_then(|extension| extension.to_str());
        self.image_facts(&source, kind, extension).await
    }

    /// 打开图片前先看的：转正后的大小、是不是动图。内置解码器不认的问 ffprobe（不会是动图）。
    pub async fn probe_picture(
        &self,
        path: &Path,
        kind: RasterSource,
    ) -> Result<ImageProbe, DecodeError> {
        let source = open(path)?;
        match self.probe_image(&source, kind).await? {
            BuiltinOutcome::Done(probe) => Ok(probe),
            BuiltinOutcome::NeedsFfmpeg { unsupported } => self
                .still_plan(path)
                .await
                .map(|plan| ImageProbe {
                    width: plan.width,
                    height: plan.height,
                    animated: false,
                })
                .map_err(|error| ffmpeg_failure(error, unsupported)),
        }
    }

    /// 转正后的原图大小；内置解码器不认的问 ffprobe。
    pub async fn picture_dimensions(
        &self,
        path: &Path,
        kind: RasterSource,
    ) -> Result<(u32, u32), DecodeError> {
        let source = open(path)?;
        match self.probe_image(&source, kind).await? {
            BuiltinOutcome::Done(probe) => Ok((probe.width, probe.height)),
            BuiltinOutcome::NeedsFfmpeg { unsupported } => self
                .still_plan(path)
                .await
                .map(|plan| (plan.width, plan.height))
                .map_err(|error| ffmpeg_failure(error, unsupported)),
        }
    }

    /// 转正后的原图大小，只问内置解码器：不认的没有，不为它另开一个程序（一次看几百张的）。
    pub async fn builtin_dimensions(
        &self,
        path: &Path,
        kind: RasterSource,
    ) -> Result<Option<(u32, u32)>, DecodeError> {
        let source = open(path)?;
        Ok(match self.probe_image(&source, kind).await? {
            BuiltinOutcome::Done(probe) => Some((probe.width, probe.height)),
            BuiltinOutcome::NeedsFfmpeg { .. } => None,
        })
    }

    /// 按路径解一张图，最大不超过 `bound`；内置解码器不认的交给 ffmpeg。
    pub async fn decode_picture(
        &self,
        path: &Path,
        kind: RasterSource,
        bound: DecodeBound,
    ) -> Result<DecodedImage, DecodeError> {
        let source = open(path)?;
        match self.decode_image(&source, kind, bound).await? {
            BuiltinOutcome::Done(decoded) => Ok(decoded),
            BuiltinOutcome::NeedsFfmpeg { unsupported } => {
                let budget = self.memory_budget();
                let decoded = async {
                    let plan = self.still_plan(path).await?;
                    let pixels = ffmpeg_still::decode(path, &plan, bound, budget).await?;
                    Ok::<_, ffmpeg_still::FfmpegStillError>(DecodedImage {
                        has_alpha: pixels.has_transparent_pixel(),
                        pixels,
                        width: plan.width,
                        height: plan.height,
                    })
                };
                decoded
                    .await
                    .map_err(|error| ffmpeg_failure(error, unsupported))
            }
        }
    }
}

/// 动图的一帧（已合成到画布上）。
#[derive(Debug, Clone)]
pub struct AnimationFrame {
    /// 从播放开始多久后出现、显示多久。
    pub position: std::time::Duration,
    pub delay: std::time::Duration,
    pub pixels: RgbaPixels,
}

/// 正在解的一串帧。worker 最多领先一帧：每收到一帧就让它接着解下一帧。
pub struct AnimationFrames {
    /// 解完（收到 `FramesEnd`）时还回池里。
    lease: Option<Lease>,
}

impl AnimationFrames {
    /// 下一帧；`None`：这一遍解完了。
    pub async fn next(&mut self) -> Result<Option<AnimationFrame>, DecodeError> {
        let Some(lease) = self.lease.as_mut() else {
            return Ok(None);
        };
        let received = lease.next().await?;
        match received.message {
            WorkerMessage::Frame(info) => {
                let pixels = single_pixel_memfd(received.fds, info.pixels)?;
                lease.send(&ParentMessage::FrameTaken, &[]).await?;
                Ok(Some(AnimationFrame {
                    position: std::time::Duration::from_micros(info.position_us),
                    delay: std::time::Duration::from_micros(info.delay_us),
                    pixels: RgbaPixels::from_shared(pixels),
                }))
            }
            WorkerMessage::Reply(Reply::FramesEnd) if received.fds.is_empty() => {
                if let Some(lease) = self.lease.take() {
                    lease.finish();
                }
                Ok(None)
            }
            WorkerMessage::Reply(Reply::Failed(message)) => Err(DecodeError::Failed(message)),
            other => Err(DecodeError::Protocol(format!(
                "unexpected {other:?} while streaming frames"
            ))),
        }
    }
}

/// 开着的 SVG：worker 里留着解析好的树。
pub struct SvgSession {
    lease: Lease,
    info: SvgInfo,
}

impl SvgSession {
    pub fn info(&self) -> SvgInfo {
        self.info
    }

    /// 把 `view`（SVG 坐标）画满 `pixels` 大小。
    pub async fn render(
        &mut self,
        view: SvgView,
        pixels: PixelSize,
    ) -> Result<RgbaPixels, DecodeError> {
        let request = Request::SvgRender(SvgRender { view, pixels });
        self.lease
            .send(&ParentMessage::Request(request), &[])
            .await?;
        match reply_of(self.lease.next().await?)? {
            Received {
                message: Reply::SvgRendered(size),
                fds,
            } if size == pixels => single_pixel_memfd(fds, size).map(RgbaPixels::from_shared),
            Received { message, .. } => Err(unexpected(message)),
        }
    }
}

impl std::fmt::Debug for SvgSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SvgSession")
            .field("info", &self.info)
            .finish()
    }
}

fn reply_of(received: Received<WorkerMessage>) -> Result<Received<Reply>, DecodeError> {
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

/// 宽高必须是正的有限数（主程序拿它算适应窗口的大小）。
fn checked_svg_info(info: SvgInfo) -> Result<SvgInfo, DecodeError> {
    let valid = |value: f32| value.is_finite() && value > 0.0;
    if valid(info.width) && valid(info.height) {
        Ok(info)
    } else {
        Err(DecodeError::Protocol("invalid SVG size".to_owned()))
    }
}

pub(crate) fn open(path: &Path) -> Result<SourceFile, DecodeError> {
    SourceFile::open(path).map_err(|error| DecodeError::Open(error.to_string()))
}

/// ffmpeg 也不行时：内置解码器认得格式只是不支持这种写法的，报它的原话（没装 ffmpeg 不该被说成
/// 「缺 ffmpeg」）。
pub(crate) fn ffmpeg_failure(
    error: ffmpeg_still::FfmpegStillError,
    unsupported: Option<String>,
) -> DecodeError {
    match (unsupported, error) {
        (Some(unsupported), _) => DecodeError::Failed(unsupported),
        (None, ffmpeg_still::FfmpegStillError::Missing) => DecodeError::FfmpegMissing,
        (None, ffmpeg_still::FfmpegStillError::TooLarge) => DecodeError::TooLarge,
        (None, error) => DecodeError::Failed(error.to_string()),
    }
}

pub(crate) fn no_fds(received: Received<Reply>) -> Result<Reply, DecodeError> {
    if !received.fds.is_empty() {
        return Err(DecodeError::Protocol(
            "unexpected file descriptors with the reply".to_owned(),
        ));
    }
    match received.message {
        Reply::Failed(message) => Err(DecodeError::Failed(message)),
        reply => Ok(reply),
    }
}

pub(crate) fn single_pixel_memfd(fds: Vec<OwnedFd>, size: PixelSize) -> Result<SharedPixels, DecodeError> {
    let [fd]: [OwnedFd; 1] = fds
        .try_into()
        .map_err(|_| DecodeError::Protocol("expected exactly one pixel memfd".to_owned()))?;
    SharedPixels::from_memfd(fd, size).map_err(|error| DecodeError::Protocol(error.to_string()))
}

/// 像素不超过请求的界限，也不比原图大（只缩不放）。
fn checked_decoded(
    info: DecodedInfo,
    pixels: SharedPixels,
    bound: DecodeBound,
) -> Result<DecodedImage, DecodeError> {
    let size = info.pixels;
    if !bound.contains(size.width, size.height)
        || size.width > info.width
        || size.height > info.height
    {
        return Err(DecodeError::Protocol(
            "decoded pixels exceed the requested bound".to_owned(),
        ));
    }
    Ok(DecodedImage {
        pixels: RgbaPixels::from_shared(pixels),
        width: info.width,
        height: info.height,
        has_alpha: info.has_alpha,
    })
}

pub(crate) fn unexpected(reply: Reply) -> DecodeError {
    match reply {
        Reply::Failed(message) => DecodeError::Failed(message),
        other => DecodeError::Protocol(format!("unexpected reply {other:?}")),
    }
}
