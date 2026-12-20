#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use file_core::{media_by_name, ImageKind, MediaByName, RasterSource};
use bennu_ui_types::image::Handle;
use sandboxed_decoding::protocol::{DecodeBound, PixelSize};
use sandboxed_decoding::{DecodeError, DecoderPool, RgbaPixels, SourceFile, DECODER_PROCESS_BYTES};
use thiserror::Error;
use tool_confinement::ToolAccess;

mod cache_format;
mod purge;

pub use cache_format::{file_uri, LARGEST_THUMBNAIL_EDGE};
use cache_format::{
    thumbnail_file_path, valid_thumbnail_dimensions, write_thumbnail, ThumbnailBucket,
};
pub use purge::keep_thumbnail_cache_trimmed;

const VIDEO_THUMBNAIL_SEEK_TIME: &str = "00:00:01";
const VIDEO_THUMBNAILER_DETAIL_CHAR_LIMIT: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThumbnailMediaKind {
    Image(ImageKind),
    Video,
}

/// 本进程内认缩略图条目用：源路径、大小、修改时间和尺寸档相同就是同一项。
/// 磁盘上的文件名另按规范算（见 `cache_format`）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThumbnailKey(String);

impl ThumbnailKey {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThumbnailSourceMetadata {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl From<&file_core::EntryMetadata> for ThumbnailSourceMetadata {
    fn from(metadata: &file_core::EntryMetadata) -> Self {
        Self {
            len: metadata.len,
            modified: metadata.modified,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbnailRequest {
    pub source: PathBuf,
    /// 这张图是哪个文件夹的封面；普通文件的缩略图画在它自己身上，没有。
    pub cover_of: Option<PathBuf>,
    /// 界面看到的源文件状态，只用来认进程内的条目（变了就换新键重新取）；
    /// 磁盘缓存的命中和写入以生成时当场读到的为准。
    pub metadata: ThumbnailSourceMetadata,
    pub max_edge: u32,
}

impl ThumbnailRequest {
    pub fn new(source: impl AsRef<Path>, metadata: ThumbnailSourceMetadata, max_edge: u32) -> Self {
        Self {
            source: source.as_ref().to_path_buf(),
            cover_of: None,
            metadata,
            max_edge,
        }
    }

    /// 画在哪个条目上。结果回来时凭它找回要这张图的条目、看它还要不要这一版：封面图多半不在哪个
    /// 列表里，按源文件找不到。
    pub fn shown_for(&self) -> &Path {
        self.cover_of.as_deref().unwrap_or(&self.source)
    }

    /// 列出来的条目要哪张缩略图：图片、视频要它自己的（指向图片、视频的链接要目标的，按链接名认类型，
    /// 版本用链接自己的：只用来认进程内的条目）；设了封面的文件夹要封面图的（读样式时看过图还在，带着
    /// 它的版本）；别的没有。主程序和选择窗按同一条规则排缩略图。
    pub fn for_entry(entry: &file_core::DirectoryEntry, max_edge: u32) -> Option<Self> {
        if let Some(cover) = entry.folder_cover() {
            return is_supported_thumbnail_media(media_by_name(&cover.path)).then(|| Self {
                cover_of: Some(entry.path().to_path_buf()),
                ..Self::new(
                    &cover.path,
                    ThumbnailSourceMetadata {
                        len: cover.len,
                        modified: cover.modified,
                    },
                    max_edge,
                )
            });
        }
        if entry.followed_kind() != file_core::FileKind::File
            || !is_supported_thumbnail_media(entry.media_by_name())
        {
            return None;
        }
        Some(Self::new(
            entry.path(),
            ThumbnailSourceMetadata::from(&entry.metadata()),
            max_edge,
        ))
    }

    pub fn key(&self) -> ThumbnailKey {
        let mut hasher = blake3::Hasher::new();
        update_hash(&mut hasher, request_path_bytes(&self.source));
        update_hash(&mut hasher, &self.metadata.len.to_le_bytes());
        update_system_time_hash(&mut hasher, self.metadata.modified);
        update_hash(&mut hasher, &self.bucket().edge().to_le_bytes());
        ThumbnailKey(hasher.finalize().to_hex().to_string())
    }

    fn bucket(&self) -> ThumbnailBucket {
        ThumbnailBucket::for_edge(self.max_edge)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedThumbnail {
    pub key: ThumbnailKey,
    pub source: PathBuf,
    pub output: PathBuf,
    pub width: u32,
    pub height: u32,
    pub cache_hit: bool,
    /// 缩略图画的是源文件哪一版：核对缓存或生成时当场读到的大小和修改时间。
    pub source_version: ThumbnailSourceMetadata,
}

impl CachedThumbnail {
    /// 显示用的图片句柄。缩略图文件按源文件地址命名，源文件换了内容就原地重写；渲染器按句柄编号
    /// 留着解码好的像素，`Handle::from_path` 的编号只由路径算，换了内容也照画旧的。这里的编号由
    /// 路径和这一版源文件一起算：同一版（界面先用空的、再用补全的大小和修改时间来要）不重复解码，
    /// 换了一版就重读文件。
    #[allow(
        clippy::disallowed_methods,
        reason = "只借它算编号；画的是自己写的缩略图缓存（可信，见解码沙箱规范）"
    )]
    pub fn image_handle(&self) -> Handle {
        let mut identity = self.output.clone().into_os_string();
        identity.push(format!(
            "\0{:?}\0{}",
            self.source_version.modified, self.source_version.len
        ));
        // 只借它由路径算编号的办法，算的是上面这串；读图仍读缩略图文件。
        Handle::Path(Handle::from_path(identity).id(), self.output.clone())
    }
}

#[derive(Debug, Error)]
pub enum ThumbnailError {
    #[error("unsupported thumbnail format for {path:?}")]
    UnsupportedFormat { path: PathBuf },
    #[error("thumbnail source {path:?} is inside thumbnail cache directory {cache_dir:?}")]
    SourceInsideCacheDirectory { path: PathBuf, cache_dir: PathBuf },
    #[error("thumbnail task failed: {0}")]
    Join(String),
    #[error("could not read image {path:?}: {source}")]
    DecodeImage {
        path: PathBuf,
        #[source]
        source: DecodeError,
    },
    #[error("could not read the frame the video thumbnailer wrote to {path:?}: {source}")]
    ReadVideoFrame {
        path: PathBuf,
        #[source]
        source: DecodeError,
    },
    #[error("could not read thumbnail source {path:?}: {source}")]
    ReadSource {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not write thumbnail {path:?}: {source}")]
    WriteThumbnail {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not find ffmpegthumbnailer or ffmpeg to generate video thumbnail for {path:?}")]
    VideoThumbnailerUnavailable { path: PathBuf },
    #[error("could not run video thumbnailer {command} for {path:?}: {source}")]
    RunVideoThumbnailer {
        path: PathBuf,
        command: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error("video thumbnailer {command} failed for {path:?}: {message}")]
    GenerateVideoThumbnail {
        path: PathBuf,
        command: &'static str,
        message: String,
    },
}

/// 有条目时传条目上记着的类别（`DirectoryEntry::media_by_name`），只有路径时传
/// `file_core::media_by_name(path)`。
pub fn is_supported_thumbnail_media(media: MediaByName) -> bool {
    thumbnail_media_kind(media).is_some()
}

/// freedesktop 缩略图规范的共享缓存目录，主程序和文件选择器都只从这里取。
pub fn thumbnail_cache_dir() -> PathBuf {
    file_core::app_dirs::user_cache_dir().join("thumbnails")
}

pub fn path_is_in_thumbnail_cache(cache_dir: impl AsRef<Path>, path: impl AsRef<Path>) -> bool {
    path.as_ref().starts_with(cache_dir)
}

/// 请求在缓存里对应的位置。
struct CacheSlot {
    media_kind: ThumbnailMediaKind,
    key: ThumbnailKey,
    uri: String,
    output: PathBuf,
}

impl CacheSlot {
    fn for_request(cache_dir: &Path, request: &ThumbnailRequest) -> Result<Self, ThumbnailError> {
        let media_kind = thumbnail_media_kind(media_by_name(&request.source)).ok_or_else(|| {
            ThumbnailError::UnsupportedFormat {
                path: request.source.clone(),
            }
        })?;
        if path_is_in_thumbnail_cache(cache_dir, &request.source) {
            return Err(ThumbnailError::SourceInsideCacheDirectory {
                path: request.source.clone(),
                cache_dir: cache_dir.to_path_buf(),
            });
        }
        let uri = file_uri(&request.source);
        Ok(Self {
            media_kind,
            key: request.key(),
            output: thumbnail_file_path(cache_dir, &uri, request.bucket()),
            uri,
        })
    }

    /// 磁盘上有对得上的缩略图（不论是谁写的）时返回它，否则带回源文件此刻的大小和修改时间供生成时写入。
    /// 只认当场读到的：请求里的是界面看到的，扫目录只读名字和类型，补上之前是空的。
    async fn cached(
        self,
        request: ThumbnailRequest,
    ) -> Result<Result<CachedThumbnail, (Self, ThumbnailSourceMetadata)>, ThumbnailError> {
        let output = self.output.clone();
        let uri = self.uri.clone();
        let source = request.source.clone();
        let (facts, dimensions) = tokio::task::spawn_blocking(move || {
            let metadata = std::fs::metadata(&source)?;
            let facts = ThumbnailSourceMetadata {
                len: metadata.len(),
                modified: metadata.modified().ok(),
            };
            Ok((facts, valid_thumbnail_dimensions(&output, &uri, facts)))
        })
        .await
        .map_err(|source| ThumbnailError::Join(source.to_string()))?
        .map_err(|source| ThumbnailError::ReadSource {
            path: request.source.clone(),
            source,
        })?;
        Ok(match dimensions {
            Some((width, height)) => Ok(CachedThumbnail {
                key: self.key,
                source: request.source,
                output: self.output,
                width,
                height,
                cache_hit: true,
                source_version: facts,
            }),
            None => Err((self, facts)),
        })
    }
}

pub async fn load_or_generate_thumbnail(
    cache_dir: impl AsRef<Path>,
    request: ThumbnailRequest,
) -> Result<CachedThumbnail, ThumbnailError> {
    let started_at = Instant::now();
    let slot = CacheSlot::for_request(cache_dir.as_ref(), &request)?;
    tracing::debug!(
        target: "thumbnails",
        source = ?request.source,
        output = ?slot.output,
        media_kind = ?slot.media_kind,
        max_edge = request.max_edge,
        "thumbnail requested"
    );
    let (slot, facts) = match slot.cached(request.clone()).await? {
        Ok(cached) => {
            tracing::debug!(
                target: "thumbnails",
                source = ?cached.source,
                output = ?cached.output,
                width = cached.width,
                height = cached.height,
                elapsed_ms = started_at.elapsed().as_millis(),
                "thumbnail cache hit"
            );
            return Ok(cached);
        }
        Err(stale) => stale,
    };
    generate_thumbnail(request, slot, facts).await
}

pub async fn load_cached_thumbnail(
    cache_dir: impl AsRef<Path>,
    request: ThumbnailRequest,
) -> Result<Option<CachedThumbnail>, ThumbnailError> {
    let slot = CacheSlot::for_request(cache_dir.as_ref(), &request)?;
    Ok(slot.cached(request).await?.ok())
}

/// 预览原图解出来的像素（已转正；原图转正后是 `full_size`）顺带存成 `request` 那一档，下次预览直接拿，
/// 不用再解一遍——第一次预览时再单独生成这一档，等于把同一张大图解两遍。`facts` 要在解码之前读：
/// 解码途中文件变了，这份缩略图下次对不上、会重做。像素小于这一档（预览按更小的地方解）时不存；
/// 磁盘上已有对得上的不重写。
pub fn store_decoded_thumbnail(
    cache_dir: &Path,
    request: &ThumbnailRequest,
    facts: ThumbnailSourceMetadata,
    (full_width, full_height): (u32, u32),
    pixels: &RgbaPixels,
) -> Result<(), ThumbnailError> {
    let slot = CacheSlot::for_request(cache_dir, request)?;
    if valid_thumbnail_dimensions(&slot.output, &slot.uri, facts).is_some() {
        return Ok(());
    }
    let edge = request.bucket().edge();
    let (width, height) = DecodeBound::within(edge, edge).fit(full_width, full_height);
    if pixels.width() < width || pixels.height() < height {
        return Ok(());
    }
    let resized;
    let image = if (pixels.width(), pixels.height()) == (width, height) {
        pixels
    } else {
        let view = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
            pixels.width(),
            pixels.height(),
            pixels.as_bytes(),
        )
        .expect("RgbaPixels always holds width × height × 4 bytes");
        let shrunk = image::imageops::thumbnail(&view, width, height);
        resized = RgbaPixels::from_vec(PixelSize { width, height }, shrunk.into_raw())
            .expect("a thumbnail holds width × height × 4 bytes");
        &resized
    };
    let temporary = temporary_output_path(&slot.output);
    write_thumbnail(image, &slot.output, &temporary, &slot.uri, facts).map_err(|source| {
        ThumbnailError::WriteThumbnail {
            path: slot.output.clone(),
            source,
        }
    })
}

/// 按档的边长生成（不按请求的边长），写成规范的 PNG 后原子替换旧文件。解码在受限的解码进程里，
/// 这里只编码它交回的像素。
async fn generate_thumbnail(
    request: ThumbnailRequest,
    slot: CacheSlot,
    facts: ThumbnailSourceMetadata,
) -> Result<CachedThumbnail, ThumbnailError> {
    let edge = request.bucket().edge();
    let temporary = temporary_output_path(&slot.output);
    let pixels = match slot.media_kind {
        ThumbnailMediaKind::Image(ImageKind::Vector) => {
            let source = open_source(&request.source)?;
            DecoderPool::shared()
                .svg_thumbnail(&source, edge)
                .await
                .map_err(|source| ThumbnailError::DecodeImage {
                    path: request.source.clone(),
                    source,
                })?
        }
        ThumbnailMediaKind::Image(ImageKind::Raster(source)) => {
            raster_thumbnail(&request.source, source, edge).await?
        }
        ThumbnailMediaKind::Video if !file_core::is_video_file(&request.source) => {
            return Err(ThumbnailError::UnsupportedFormat {
                path: request.source,
            });
        }
        ThumbnailMediaKind::Video => video_thumbnail(&request.source, edge).await?,
    };
    let (width, height) = (pixels.width(), pixels.height());
    let output = slot.output.clone();
    let uri = slot.uri.clone();
    // 压缩、写文件会阻塞，放到 blocking 线程池。
    tokio::task::spawn_blocking(move || {
        write_thumbnail(&pixels, &output, &temporary, &uri, facts).map_err(|source| {
            ThumbnailError::WriteThumbnail {
                path: output,
                source,
            }
        })
    })
    .await
    .map_err(|source| ThumbnailError::Join(source.to_string()))??;
    Ok(CachedThumbnail {
        key: slot.key,
        source: request.source,
        output: slot.output,
        width,
        height,
        cache_hit: false,
        source_version: facts,
    })
}

fn open_source(path: &Path) -> Result<SourceFile, ThumbnailError> {
    SourceFile::open(path).map_err(|source| ThumbnailError::ReadSource {
        path: path.to_path_buf(),
        source,
    })
}

/// 比这一档小的原图不放大（同 gnome-desktop），显示时再缩放。
async fn raster_thumbnail(
    path: &Path,
    source: RasterSource,
    edge: u32,
) -> Result<RgbaPixels, ThumbnailError> {
    DecoderPool::shared()
        .decode_picture(path, source, DecodeBound::within(edge, edge))
        .await
        .map(|decoded| decoded.pixels)
        .map_err(|source| ThumbnailError::DecodeImage {
            path: path.to_path_buf(),
            source,
        })
}

/// 视频缩略图命令只会写普通 PNG：写进只给这一次的私有临时目录（受限的工具只能写那里；不能写缓存目录，
/// 不然被坏视频控制的工具能改掉别的缩略图），再交给解码进程读回来，然后按规范写一遍。目录随函数结束删掉。
async fn video_thumbnail(source: &Path, edge: u32) -> Result<RgbaPixels, ThumbnailError> {
    let scratch_directory = tempfile::Builder::new()
        .prefix("bennu-video-thumbnail-")
        .tempdir()
        .map_err(|source| ThumbnailError::WriteThumbnail {
            path: std::env::temp_dir(),
            source,
        })?;
    let scratch = scratch_directory.path().join("frame.png");
    let pool = DecoderPool::shared();
    let reservation = pool.memory_budget().reserve(DECODER_PROCESS_BYTES).await;
    let thumbnailer = {
        let (source, scratch) = (source.to_path_buf(), scratch.clone());
        tokio::task::spawn_blocking(move || run_video_thumbnailer(&source, &scratch, edge))
    };
    thumbnailer
        .await
        .map_err(|source| ThumbnailError::Join(source.to_string()))??;
    drop(reservation);
    pool.decode_picture(
        &scratch,
        RasterSource::Picture,
        DecodeBound::within(edge, edge),
    )
    .await
    .map(|frame| frame.pixels)
    .map_err(|source| ThumbnailError::ReadVideoFrame {
        path: scratch.clone(),
        source,
    })
}

/// 读那个视频，只能写放成品的私有目录。
fn video_tool_access(source: &Path, output: &Path) -> ToolAccess {
    let access = ToolAccess::reading(source);
    match output.parent() {
        Some(directory) => access.and_writing(directory),
        None => access,
    }
}

pub async fn load_image_dimensions(source: impl AsRef<Path>) -> Result<(u32, u32), ThumbnailError> {
    let path = source.as_ref();
    let started_at = Instant::now();
    tracing::debug!(
        target: "thumbnails",
        source = ?path,
        "image dimensions requested"
    );
    let dimensions = image_dimensions(path).await;
    match &dimensions {
        Ok((width, height)) => tracing::debug!(
            target: "thumbnails",
            source = ?path,
            width,
            height,
            elapsed_ms = started_at.elapsed().as_millis(),
            "image dimensions loaded"
        ),
        Err(error) => tracing::debug!(
            target: "thumbnails",
            source = ?path,
            error = %error,
            elapsed_ms = started_at.elapsed().as_millis(),
            "image dimensions failed"
        ),
    }
    dimensions
}

/// 名字认不出类型、但用户在设置里加了后缀的，按普通像素图试。
async fn image_dimensions(path: &Path) -> Result<(u32, u32), ThumbnailError> {
    let pool = DecoderPool::shared();
    let decode_error = |source| ThumbnailError::DecodeImage {
        path: path.to_path_buf(),
        source,
    };
    match media_by_name(path)
        .image_kind()
        .unwrap_or(ImageKind::Raster(RasterSource::Picture))
    {
        ImageKind::Vector => {
            let info = pool
                .svg_info(&open_source(path)?)
                .await
                .map_err(decode_error)?;
            let size = info.rounded_size();
            Ok((size.width, size.height))
        }
        ImageKind::Raster(source) => pool
            .picture_dimensions(path, source)
            .await
            .map_err(decode_error),
    }
}

fn run_video_thumbnailer(
    source: &Path,
    output: &Path,
    max_edge: u32,
) -> Result<(), ThumbnailError> {
    match run_ffmpegthumbnailer(source, output, max_edge) {
        Ok(()) => Ok(()),
        Err(first_error) => match run_ffmpeg(source, output, max_edge) {
            Ok(()) => Ok(()),
            Err(ThumbnailError::VideoThumbnailerUnavailable { .. }) => Err(first_error),
            Err(second_error) => Err(second_error),
        },
    }
}

fn run_ffmpegthumbnailer(
    source: &Path,
    output: &Path,
    max_edge: u32,
) -> Result<(), ThumbnailError> {
    let command_output =
        tool_confinement::std_command("ffmpegthumbnailer", &video_tool_access(source, output))
            .arg("-i")
            .arg(source)
            .arg("-o")
            .arg(output)
            .arg("-s")
            .arg(max_edge.to_string())
            .arg("-t")
            .arg("10%")
            .output();
    handle_video_thumbnailer_output("ffmpegthumbnailer", source, command_output)
}

fn run_ffmpeg(source: &Path, output: &Path, max_edge: u32) -> Result<(), ThumbnailError> {
    let scale_filter = format!("scale={max_edge}:{max_edge}:force_original_aspect_ratio=decrease");
    let command_output =
        tool_confinement::std_command("ffmpeg", &video_tool_access(source, output))
            .arg("-hide_banner")
            .arg("-loglevel")
            .arg("error")
            .arg("-y")
            // 缩略图只要一帧，单线程解：多线程解码每个线程各留一套帧缓冲，实测常驻 103 MB → 79 MB。
            // 不改成只解关键帧：关键帧隔得远的视频会取到片头（常是黑屏）。
            .args(["-threads", "1"])
            .arg("-ss")
            .arg(VIDEO_THUMBNAIL_SEEK_TIME)
            .arg("-i")
            .arg(source)
            .arg("-frames:v")
            .arg("1")
            .arg("-vf")
            .arg(scale_filter)
            .arg("-f")
            .arg("image2")
            .arg("-vcodec")
            .arg("png")
            .arg(output)
            .output();
    handle_video_thumbnailer_output("ffmpeg", source, command_output)
}

fn handle_video_thumbnailer_output(
    command: &'static str,
    path: &Path,
    output: std::io::Result<Output>,
) -> Result<(), ThumbnailError> {
    match output {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(ThumbnailError::GenerateVideoThumbnail {
            path: path.to_path_buf(),
            command,
            message: video_thumbnailer_failure_message(&output),
        }),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            Err(ThumbnailError::VideoThumbnailerUnavailable {
                path: path.to_path_buf(),
            })
        }
        Err(source) => Err(ThumbnailError::RunVideoThumbnailer {
            path: path.to_path_buf(),
            command,
            source,
        }),
    }
}

fn video_thumbnailer_failure_message(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if !stderr.is_empty() {
        return bounded_video_thumbnailer_detail(&stderr);
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !stdout.is_empty() {
        return bounded_video_thumbnailer_detail(&stdout);
    }
    format!("exit status {}", output.status)
}

fn bounded_video_thumbnailer_detail(detail: &str) -> String {
    let mut detail = detail.chars();
    let mut bounded = detail
        .by_ref()
        .take(VIDEO_THUMBNAILER_DETAIL_CHAR_LIMIT)
        .collect::<String>();
    if detail.next().is_some() {
        bounded.pop();
        bounded.push('…');
    }
    bounded
}

/// 名字定不下来的视频后缀也先算，生成时再看内容。
fn thumbnail_media_kind(media: MediaByName) -> Option<ThumbnailMediaKind> {
    match media {
        MediaByName::Image(kind) => Some(ThumbnailMediaKind::Image(kind)),
        MediaByName::Video | MediaByName::MaybeVideo => Some(ThumbnailMediaKind::Video),
        MediaByName::Audio | MediaByName::Other => None,
    }
}

/// 与成品同目录，名字以 `.png` 结尾：崩溃留下的也会被定期清理按时间删掉。
fn temporary_output_path(output: &Path) -> PathBuf {
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let stem = output
        .file_stem()
        .map(|stem| stem.to_string_lossy())
        .unwrap_or_else(|| "thumbnail".into());
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    parent.join(format!(".{stem}.{}.{}.tmp.png", std::process::id(), unique))
}

#[cfg(unix)]
fn request_path_bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

#[cfg(not(unix))]
fn request_path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().as_bytes().to_vec()
}

#[cfg(unix)]
fn update_hash(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    update_hash_inner(hasher, bytes);
}

#[cfg(not(unix))]
fn update_hash(hasher: &mut blake3::Hasher, bytes: impl AsRef<[u8]>) {
    update_hash_inner(hasher, bytes.as_ref());
}

fn update_hash_inner(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn update_system_time_hash(hasher: &mut blake3::Hasher, time: Option<SystemTime>) {
    match time {
        Some(time) => match time.duration_since(UNIX_EPOCH) {
            Ok(duration) => {
                update_hash(hasher, b"mtime+");
                update_hash(hasher, &duration.as_secs().to_le_bytes());
                update_hash(hasher, &duration.subsec_nanos().to_le_bytes());
            }
            Err(error) => {
                let duration = error.duration();
                update_hash(hasher, b"mtime-");
                update_hash(hasher, &duration.as_secs().to_le_bytes());
                update_hash(hasher, &duration.subsec_nanos().to_le_bytes());
            }
        },
        None => update_hash(hasher, b"mtime-none"),
    }
}
