//! 交出去之前先处理文件。选中格式不符时自动转换：调用方用过滤规则限定格式（只收 JPG、只收 MP3……）时，
//! 能转换成那种格式的文件也列出来；确认时先用主程序同一个转换引擎（`file_core::convert_file_with_controls`，
//! 图片在沙箱进程里解码）转好，再把转换后的文件交给调用方。勾了「去掉照片的拍摄地点」时，照片交出去的是
//! 没有地点的副本（要转换的照片转换时就不带照片信息）；勾了「缩小大图片」时，长边超过
//! [`SHRUNK_LONG_EDGE`] 的图片交出去的是缩小的副本。处理在 main 层跑，会话只记进度与结果。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use file_core::entry::{DirectoryEntry, FileKind};
use file_core::{
    AudioChannelSpec, AudioTargetFormat, ConversionEncoderAvailability, ConversionQualityPreset,
    ConversionRequest, ConversionTarget, ImageKind, ImageTargetFormat, MediaByName, MediaEdits,
    OutputLocation, PhotoMetadata, QualitySpec, RasterSource, ResizeSpec, VideoTargetFormat,
};

/// 「缩小大图片」缩到的长边（像素）：2K 屏上看满屏也清楚，手机照片缩到这么大一般只剩一两 MB，
/// 网页上传的大小限制多半在这之上。
pub(crate) const SHRUNK_LONG_EDGE: u32 = 2560;

/// 交出去之前要对一个文件做的事（输出目录由执行的一方定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preparation {
    /// 转成调用方要的格式；照片信息带不带由拍摄地点的选项定，勾了缩小时图片顺便缩小。
    Convert {
        target: ConversionTarget,
        photo_metadata: PhotoMetadata,
        resize: ResizeSpec,
    },
    /// 格式不用转的照片：`shrink_into` 有值时比 [`SHRUNK_LONG_EDGE`] 大的缩小、写成这种格式；
    /// 不用缩小的按 `location` 只去掉拍摄地点（没有地点就原样交出去）。
    Photo {
        kind: RasterSource,
        shrink_into: Option<ConversionTarget>,
        location: PhotoLocation,
    },
}

/// 一个要先处理的文件。
pub(crate) type PendingPreparation = (PathBuf, Preparation);

/// 交出去的照片带不带拍摄地点（底栏的勾选框，跨窗口记忆）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PhotoLocation {
    #[default]
    Keep,
    Remove,
}

impl PhotoLocation {
    /// 要重新编码时照片信息怎么带。
    pub(crate) fn photo_metadata(self) -> PhotoMetadata {
        match self {
            Self::Keep => PhotoMetadata::Keep,
            Self::Remove => PhotoMetadata::Strip,
        }
    }
}

/// 交出去的大图片缩不缩小（底栏的勾选框，跨窗口记忆）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ImageSize {
    #[default]
    Original,
    Shrunk,
}

use super::entry_list::first_chosen_in;
use super::{PickerSession, SessionEffect};
use crate::picker_request::{FilePattern, PickerKind};

/// 源文件是哪一类：只在同类之间转（视频还能抽出声音）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceFamily {
    Image,
    Video,
    Audio,
}

fn source_family(entry: &DirectoryEntry) -> Option<SourceFamily> {
    if entry.followed_kind() != FileKind::File {
        return None;
    }
    match entry.media_by_name() {
        // 矢量图（SVG）转换引擎不收。
        MediaByName::Image(ImageKind::Raster(_)) => Some(SourceFamily::Image),
        MediaByName::Video | MediaByName::MaybeVideo => Some(SourceFamily::Video),
        MediaByName::Audio => Some(SourceFamily::Audio),
        MediaByName::Image(ImageKind::Vector) | MediaByName::Other => None,
    }
}

/// 过滤模式要的扩展名：`*.jpg` 直接取；具体的 MIME 类型按常见扩展名；通配（`image/*`）不定格式。
fn pattern_extension(pattern: &FilePattern) -> Option<String> {
    match pattern {
        FilePattern::Glob(glob) => {
            let extension = glob.strip_prefix("*.")?;
            (!extension.is_empty() && !extension.contains(['*', '?', '[', '.']))
                .then(|| extension.to_ascii_lowercase())
        }
        FilePattern::Mime(mime) => {
            let extension = match mime.to_ascii_lowercase().as_str() {
                "image/jpeg" | "image/jpg" | "image/pjpeg" => "jpg",
                "image/png" => "png",
                "image/webp" => "webp",
                "image/avif" => "avif",
                "image/jxl" => "jxl",
                "image/tiff" => "tiff",
                "image/bmp" | "image/x-bmp" => "bmp",
                "image/gif" => "gif",
                "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
                "video/mp4" => "mp4",
                "video/x-matroska" => "mkv",
                "video/webm" => "webm",
                "video/quicktime" => "mov",
                "video/x-msvideo" => "avi",
                "audio/mpeg" | "audio/mp3" => "mp3",
                "audio/mp4" | "audio/x-m4a" | "audio/aac" => "m4a",
                "audio/ogg" | "audio/vorbis" => "ogg",
                "audio/opus" => "opus",
                "audio/flac" | "audio/x-flac" => "flac",
                "audio/wav" | "audio/x-wav" | "audio/vnd.wave" => "wav",
                _ => return None,
            };
            Some(extension.to_owned())
        }
    }
}

/// 这一类源要转成这个扩展名时用哪种输出（同一个容器选兼容性最好的编码）。
fn target_for(family: SourceFamily, extension: &str) -> Option<ConversionTarget> {
    let audio = || {
        Some(ConversionTarget::Audio(match extension {
            "mp3" => AudioTargetFormat::Mp3,
            "m4a" | "aac" => AudioTargetFormat::M4a,
            "opus" => AudioTargetFormat::Opus,
            "ogg" | "oga" => AudioTargetFormat::Ogg,
            "flac" => AudioTargetFormat::Flac,
            "wav" => AudioTargetFormat::Wav,
            _ => return None,
        }))
    };
    match family {
        SourceFamily::Image => Some(ConversionTarget::Image(match extension {
            "jpg" | "jpeg" | "jpe" => ImageTargetFormat::Jpeg,
            "png" => ImageTargetFormat::Png,
            "webp" => ImageTargetFormat::Webp,
            "avif" => ImageTargetFormat::Avif,
            "jxl" => ImageTargetFormat::Jxl,
            "tif" | "tiff" => ImageTargetFormat::Tiff,
            "bmp" => ImageTargetFormat::Bmp,
            "gif" => ImageTargetFormat::Gif,
            "ico" => ImageTargetFormat::Ico,
            _ => return None,
        })),
        SourceFamily::Video => {
            let video = match extension {
                "mp4" | "m4v" => VideoTargetFormat::Mp4H264,
                "mkv" => VideoTargetFormat::MkvH265,
                "webm" => VideoTargetFormat::WebmVp9,
                "mov" => VideoTargetFormat::MovH264,
                "avi" => VideoTargetFormat::AviMpeg4,
                "gif" => VideoTargetFormat::Gif,
                // 只收音频时，视频抽出声音。
                _ => return audio(),
            };
            Some(ConversionTarget::Video(video))
        }
        SourceFamily::Audio => audio(),
    }
}

/// 这台机器能不能转成它（还没探测完时按没有 ffmpeg 算）。
fn target_available(target: ConversionTarget, encoders: &ConversionEncoderAvailability) -> bool {
    match target {
        ConversionTarget::Image(format) => encoders.supports_lossy_image(format),
        ConversionTarget::Video(format) => encoders.supports_video(format),
        ConversionTarget::Audio(format) => encoders.supports_audio(format),
    }
}

/// 无损的格式按无损转，其余用“高”档；尺寸按 `resize`，照片信息按 `photo_metadata`。
pub(crate) fn conversion_request(
    source: PathBuf,
    target: ConversionTarget,
    photo_metadata: PhotoMetadata,
    resize: ResizeSpec,
    output: &Path,
    encoders: &ConversionEncoderAvailability,
) -> ConversionRequest {
    let lossless = matches!(
        target,
        ConversionTarget::Image(
            ImageTargetFormat::Png
                | ImageTargetFormat::Tiff
                | ImageTargetFormat::Bmp
                | ImageTargetFormat::Ico
        ) | ConversionTarget::Audio(AudioTargetFormat::Flac | AudioTargetFormat::Wav)
    );
    ConversionRequest {
        source,
        target,
        quality: if lossless {
            QualitySpec::Lossless
        } else {
            QualitySpec::Preset(ConversionQualityPreset::High)
        },
        resize,
        fps_override: None,
        audio_channels: AudioChannelSpec::Keep,
        edits: MediaEdits::default(),
        photo_metadata,
        output: OutputLocation::Directory(output.to_path_buf()),
        tuning: Default::default(),
        encoders: encoders.clone(),
    }
}

/// 一次处理的结果。
#[derive(Debug, Clone)]
pub(crate) enum ConversionOutcome {
    /// 换了文件的源文件和换成的文件（没有拍摄地点、原样交出去的不在里面）。
    Converted(Vec<(PathBuf, PathBuf)>),
    Cancelled,
    Failed(String),
}

/// 会话里的转换状态。
#[derive(Debug, Default)]
pub(crate) struct ConversionState {
    encoders: ConversionEncoderAvailability,
    /// 正在转：要交回的全部路径（按选中顺序）、已转完几个、要转几个。
    running: Option<RunningConversion>,
    failure: Option<ConversionFailure>,
    photo_location: PhotoLocation,
    image_size: ImageSize,
}

impl ConversionState {
    pub(super) fn new(photo_location: PhotoLocation, image_size: ImageSize) -> Self {
        Self {
            photo_location,
            image_size,
            ..Self::default()
        }
    }
}

/// 上一次没转成：说的是这几个文件照这样转不成，换了文件或者转法就不算数了。
#[derive(Debug)]
struct ConversionFailure {
    tried: Vec<PendingPreparation>,
    reason: String,
}

#[derive(Debug)]
struct RunningConversion {
    paths: Vec<PathBuf>,
    finished: usize,
    total: usize,
}

impl PickerSession {
    /// 这个条目要转换成什么才合调用方的规则；本来就合规则、或转不过去的返回 None。
    pub(crate) fn conversion_target(&self, entry: &DirectoryEntry) -> Option<ConversionTarget> {
        if self
            .active_filter
            .entry_allowed(&entry.name().to_string_lossy(), entry.followed_kind())
        {
            return None;
        }
        self.conversion_target_of_rejected(entry)
    }

    /// 已知过滤规则不收它时：能转成规则要的哪种格式。
    pub(super) fn conversion_target_of_rejected(
        &self,
        entry: &DirectoryEntry,
    ) -> Option<ConversionTarget> {
        if !matches!(
            self.kind,
            PickerKind::OpenFile {
                directory: false,
                ..
            }
        ) {
            return None;
        }
        let rule = self.active_filter.active_rule()?;
        let family = source_family(entry)?;
        rule.patterns
            .iter()
            .filter_map(pattern_extension)
            .filter_map(|extension| target_for(family, &extension))
            .find(|target| target_available(*target, &self.conversion.encoders))
    }

    /// ffmpeg 的编码器探测完了：能转的文件可能多了，重排行。
    pub(crate) fn set_conversion_encoders(&mut self, encoders: ConversionEncoderAvailability) {
        self.conversion.encoders = encoders;
        self.refresh_rows();
    }

    pub(crate) fn conversion_encoders(&self) -> &ConversionEncoderAvailability {
        &self.conversion.encoders
    }

    /// 正在转换：（转完几个，一共几个）。
    pub(crate) fn conversion_progress(&self) -> Option<(usize, usize)> {
        self.conversion
            .running
            .as_ref()
            .map(|running| (running.finished, running.total))
    }

    pub(crate) fn conversion_failure(&self) -> Option<&str> {
        let failure = self.conversion.failure.as_ref()?;
        Some(&failure.reason)
    }

    /// 选中的里面头一个要先转换的转成什么（底栏提示用）。
    pub(crate) fn first_conversion(&self) -> Option<ConversionTarget> {
        let scope = self.scope();
        let first = first_chosen_in(&self.selection, &scope.converting)?;
        self.conversion_target(scope.entry(first))
    }

    pub(crate) fn photo_location(&self) -> PhotoLocation {
        self.conversion.photo_location
    }

    pub(super) fn photo_location_chosen(&mut self, choice: PhotoLocation) {
        self.conversion.photo_location = choice;
    }

    pub(crate) fn image_size(&self) -> ImageSize {
        self.conversion.image_size
    }

    pub(super) fn image_size_chosen(&mut self, choice: ImageSize) {
        self.conversion.image_size = choice;
    }

    /// 底栏要不要放照片的勾选框（拍摄地点、缩小）：选文件的窗口里选中了照片时。
    pub(crate) fn offers_photo_options(&self) -> bool {
        matches!(
            self.kind,
            PickerKind::OpenFile {
                directory: false,
                ..
            }
        ) && first_chosen_in(&self.selection, &self.scope().photos).is_some()
    }

    /// 这个选中的文件交出去之前要做什么。
    fn preparation(&self, entry: &DirectoryEntry) -> Option<Preparation> {
        let location = self.conversion.photo_location;
        let shrink = self.conversion.image_size == ImageSize::Shrunk;
        if let Some(target) = self.conversion_target(entry) {
            // 反正要重新编码：图片顺便缩小（缩只缩大的，不放大）。
            let resize = match target {
                ConversionTarget::Image(_) if shrink => ResizeSpec::LongEdge(SHRUNK_LONG_EDGE),
                _ => ResizeSpec::Keep,
            };
            return Some(Preparation::Convert {
                target,
                photo_metadata: location.photo_metadata(),
                resize,
            });
        }
        let kind = photo_kind(entry)?;
        let shrink_into = shrink.then(|| self.shrunk_format(entry));
        (shrink_into.is_some() || location == PhotoLocation::Remove).then_some(Preparation::Photo {
            kind,
            shrink_into,
            location,
        })
    }

    /// 缩小的图片写成什么格式：原来的格式，这台机器写不了的（HEIC、RAW……）写成 JPEG。
    fn shrunk_format(&self, entry: &DirectoryEntry) -> ConversionTarget {
        let extension = entry
            .path()
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
        extension
            .and_then(|extension| target_for(SourceFamily::Image, &extension))
            .filter(|target| target_available(*target, &self.conversion.encoders))
            .unwrap_or(ConversionTarget::Image(ImageTargetFormat::Jpeg))
    }

    /// 选中的里面要先处理的，按选中顺序。
    fn preparations(&self) -> Vec<PendingPreparation> {
        let scope = self.scope();
        let chosen = self.selection.iter().map(|row| scope.entry(row));
        chosen
            .filter_map(|entry| Some((entry.path().to_path_buf(), self.preparation(entry)?)))
            .collect()
    }

    pub(super) fn drop_outdated_conversion_failure(&mut self) {
        if self
            .conversion
            .failure
            .as_ref()
            .is_some_and(|failure| failure.tried != self.preparations())
        {
            self.conversion.failure = None;
        }
    }

    /// 确认时：选中的里面有要先处理的就先处理，否则返回 None 照常交回。
    pub(super) fn begin_conversion(&mut self, paths: &[PathBuf]) -> Option<SessionEffect> {
        let requests = self.preparations();
        if requests.is_empty() {
            return None;
        }
        self.conversion.failure = None;
        self.conversion.running = Some(RunningConversion {
            paths: paths.to_vec(),
            finished: 0,
            total: requests.len(),
        });
        Some(SessionEffect::PrepareFiles(requests))
    }

    pub(super) fn conversion_progressed(&mut self, finished: usize) {
        if let Some(running) = &mut self.conversion.running {
            running.finished = finished;
        }
    }

    /// 转完：全部成功才交回（源文件换成转出来的文件，顺序不变）；取消回到选择；失败显示原因。
    pub(super) fn conversion_finished(&mut self, outcome: ConversionOutcome) -> SessionEffect {
        let Some(running) = self.conversion.running.take() else {
            return SessionEffect::None;
        };
        match outcome {
            ConversionOutcome::Converted(outputs) => {
                let mut outputs: HashMap<PathBuf, PathBuf> = outputs.into_iter().collect();
                let paths = running
                    .paths
                    .into_iter()
                    .map(|path| outputs.remove(&path).unwrap_or(path))
                    .collect();
                self.reply_confirmed(paths)
            }
            ConversionOutcome::Cancelled => SessionEffect::None,
            ConversionOutcome::Failed(reason) => {
                // 转的时候换了选中也要说一声没转成，所以记眼前的，不记当初交去转的。
                let tried = self.preparations();
                self.conversion.failure = Some(ConversionFailure { tried, reason });
                SessionEffect::None
            }
        }
    }

    /// 取消按钮 / Esc：转换中先停转换（窗口不关），否则关窗。
    pub(super) fn dismiss_pressed(&mut self) -> SessionEffect {
        if self.conversion.running.is_some() {
            return SessionEffect::CancelConversion;
        }
        self.finish_cancelled()
    }

    pub(super) fn conversion_running(&self) -> bool {
        self.conversion.running.is_some()
    }
}

/// 照片：能带拍摄地点、能缩小的像素图（矢量图都不是）。
pub(super) fn photo_kind(entry: &DirectoryEntry) -> Option<RasterSource> {
    match (entry.followed_kind(), entry.media_by_name()) {
        (FileKind::File, MediaByName::Image(ImageKind::Raster(kind))) => Some(kind),
        _ => None,
    }
}

/// 转换输出的总目录：Bennu 的缓存里（不往用户的文件夹里写）。
pub(crate) fn conversion_cache_root() -> PathBuf {
    file_core::app_dirs::app_cache_dir().join("picker-conversions")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_map_to_extensions() {
        for (pattern, expected) in [
            (FilePattern::Glob("*.JPG".into()), Some("jpg")),
            (FilePattern::Glob("*.tar.gz".into()), None),
            (FilePattern::Glob("*.*".into()), None),
            (FilePattern::Mime("image/jpeg".into()), Some("jpg")),
            (FilePattern::Mime("audio/mpeg".into()), Some("mp3")),
            (FilePattern::Mime("image/*".into()), None),
        ] {
            assert_eq!(
                pattern_extension(&pattern).as_deref(),
                expected,
                "{pattern:?}"
            );
        }
    }

    #[test]
    fn targets_stay_within_a_family_and_video_can_become_audio() {
        assert_eq!(
            target_for(SourceFamily::Image, "jpeg"),
            Some(ConversionTarget::Image(ImageTargetFormat::Jpeg))
        );
        assert_eq!(target_for(SourceFamily::Image, "mp4"), None);
        assert_eq!(
            target_for(SourceFamily::Video, "mp4"),
            Some(ConversionTarget::Video(VideoTargetFormat::Mp4H264))
        );
        assert_eq!(
            target_for(SourceFamily::Video, "mp3"),
            Some(ConversionTarget::Audio(AudioTargetFormat::Mp3))
        );
        assert_eq!(target_for(SourceFamily::Audio, "png"), None);
    }

    #[test]
    fn image_crate_targets_need_no_ffmpeg_and_others_wait_for_the_probe() {
        assert!(target_available(
            ConversionTarget::Image(ImageTargetFormat::Jpeg),
            &ConversionEncoderAvailability::unavailable()
        ));
        assert!(!target_available(
            ConversionTarget::Image(ImageTargetFormat::Webp),
            &ConversionEncoderAvailability::unavailable()
        ));
        let encoders = ConversionEncoderAvailability::from_encoder_names(["libmp3lame"]);
        assert!(target_available(
            ConversionTarget::Audio(AudioTargetFormat::Mp3),
            &encoders
        ));
        assert!(!target_available(
            ConversionTarget::Audio(AudioTargetFormat::Opus),
            &encoders
        ));
    }

    #[test]
    fn lossless_targets_convert_losslessly_and_others_at_high_quality() {
        let output = Path::new("/tmp/out");
        let png = conversion_request(
            PathBuf::from("/a.jpg"),
            ConversionTarget::Image(ImageTargetFormat::Png),
            PhotoMetadata::Keep,
            ResizeSpec::Keep,
            output,
            &ConversionEncoderAvailability::unavailable(),
        );
        assert_eq!(png.quality, QualitySpec::Lossless);
        let jpeg = conversion_request(
            PathBuf::from("/a.png"),
            ConversionTarget::Image(ImageTargetFormat::Jpeg),
            PhotoMetadata::Keep,
            ResizeSpec::LongEdge(SHRUNK_LONG_EDGE),
            output,
            &ConversionEncoderAvailability::unavailable(),
        );
        assert_eq!(
            jpeg.quality,
            QualitySpec::Preset(ConversionQualityPreset::High)
        );
        assert_eq!(jpeg.output, OutputLocation::Directory(output.to_path_buf()));
        assert_eq!(jpeg.resize, ResizeSpec::LongEdge(SHRUNK_LONG_EDGE));
    }
}
