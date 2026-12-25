//! 探测 ffmpeg 安装:命令在不在、有哪些编码器,以及媒体有没有音轨。

use std::collections::HashSet;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use tokio::process::Command;
use tool_confinement::ToolAccess;

use super::card::{card_encoding, CardEncoder, CardEncoding};
use super::{AudioTargetFormat, ImageTargetFormat, VideoEncoder, VideoTargetFormat};

/// 与 7z 的候选名循环同模式:预留给发行版改名场景。
pub(super) const FFMPEG_TOOL_CANDIDATES: [&str; 1] = ["ffmpeg"];
pub(super) const FFPROBE_TOOL_CANDIDATES: [&str; 1] = ["ffprobe"];

/// UI 与执行层共用的 ffmpeg 可执行文件发现:spawn `-version` 成功即视为存在。
pub async fn locate_media_tool(candidates: &[&str]) -> Option<String> {
    for candidate in candidates {
        let spawn_check = Command::new(candidate)
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = spawn_check {
            let _ = child.wait().await;
            return Some((*candidate).to_owned());
        }
    }
    None
}

/// 编码器可用性:UI 据此禁用系统 ffmpeg 不支持的目标格式选项,每个转换请求带着它,引擎不用逐个文件再探。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversionEncoderAvailability {
    encoder_names: Arc<HashSet<String>>,
    card: Option<Arc<CardEncoding>>,
}

impl ConversionEncoderAvailability {
    /// 空集表示 ffmpeg 不可用或探测失败。
    pub fn is_empty(&self) -> bool {
        self.encoder_names.is_empty()
    }

    /// UI 初始状态:尚未探测到任何编码器。
    pub fn unavailable() -> Self {
        Self::default()
    }

    /// 名字与 `ffmpeg -encoders` 列出的一致(`libx264`、`aac`……)。显卡的编码器列了也不算能用,要在卡上试过。
    pub fn from_encoder_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            encoder_names: Arc::new(names.into_iter().map(str::to_owned).collect()),
            card: None,
        }
    }

    pub(super) fn with_card(self, card: CardEncoding) -> Self {
        Self {
            card: Some(Arc::new(card)),
            ..self
        }
    }

    /// 能编出这个目标的视频编码器,第一个是不指定时用的。
    pub fn video_encoders(&self, format: VideoTargetFormat) -> Vec<VideoEncoder> {
        VideoEncoder::choices(format)
            .iter()
            .copied()
            .filter(|&encoder| {
                if encoder.needs_a_card() {
                    self.card_encoder(encoder).is_some()
                } else {
                    // mpeg4 是内置编码器，有 ffmpeg 就有。
                    encoder == VideoEncoder::Mpeg4 && !self.is_empty()
                        || self.contains(encoder.traits().name)
                }
            })
            .collect()
    }

    /// 这个编码器在显卡上的哪里编;不是显卡的、这块卡不会的都是 `None`。
    pub(super) fn card_encoder(&self, encoder: VideoEncoder) -> Option<CardEncoder<'_>> {
        self.card.as_ref()?.encoder(encoder)
    }

    /// 在显卡上编,界面据此标出来。
    pub fn encodes_on_card(&self, encoder: VideoEncoder) -> bool {
        self.card_encoder(encoder).is_some()
    }

    pub fn supports_video(&self, format: VideoTargetFormat) -> bool {
        match format {
            // gif 是内置编码器。
            VideoTargetFormat::Gif => !self.is_empty(),
            VideoTargetFormat::Mp4H264
            | VideoTargetFormat::Mp4H265
            | VideoTargetFormat::MkvH265
            | VideoTargetFormat::MkvAv1
            | VideoTargetFormat::WebmVp9
            | VideoTargetFormat::WebmAv1
            | VideoTargetFormat::MovH264
            | VideoTargetFormat::AviMpeg4 => !self.video_encoders(format).is_empty(),
        }
    }

    pub fn supports_audio(&self, format: AudioTargetFormat) -> bool {
        match format {
            AudioTargetFormat::Mp3 => self.encoder_names.contains("libmp3lame"),
            // aac、flac、pcm_s16le 是内置编码器。
            AudioTargetFormat::M4a => self.encoder_names.contains("aac"),
            AudioTargetFormat::Opus => self.encoder_names.contains("libopus"),
            AudioTargetFormat::Flac => self.encoder_names.contains("flac"),
            AudioTargetFormat::Ogg => self.encoder_names.contains("libvorbis"),
            AudioTargetFormat::Wav => self.encoder_names.contains("pcm_s16le"),
        }
    }

    pub fn supports_lossy_image(&self, format: ImageTargetFormat) -> bool {
        match format {
            ImageTargetFormat::Webp => {
                self.encoder_names.contains("libwebp_anim")
                    || self.encoder_names.contains("libwebp")
            }
            ImageTargetFormat::Avif => self.any(&["libsvtav1", "libaom-av1"]),
            ImageTargetFormat::Jxl => self.encoder_names.contains("libjxl"),
            ImageTargetFormat::Gif => !self.is_empty(),
            // 这几种由 image crate 处理,不依赖 ffmpeg。
            ImageTargetFormat::Jpeg
            | ImageTargetFormat::Png
            | ImageTargetFormat::Tiff
            | ImageTargetFormat::Bmp
            | ImageTargetFormat::Ico => true,
        }
    }

    pub fn contains(&self, name: &str) -> bool {
        self.encoder_names.contains(name)
    }

    fn any(&self, names: &[&str]) -> bool {
        names.iter().any(|name| self.contains(name))
    }
}

/// 系统 ffmpeg 有的编码器,加上画屏幕的那块显卡真会编的几种;ffmpeg 缺失时返回空集,由 UI 统一禁用选项。
pub async fn available_conversion_encoders() -> ConversionEncoderAvailability {
    let Some(ffmpeg_command) = locate_media_tool(&FFMPEG_TOOL_CANDIDATES).await else {
        return ConversionEncoderAvailability::unavailable();
    };
    let (listed, card) = tokio::join!(
        listed_encoders(&ffmpeg_command),
        card_encoding(&ffmpeg_command)
    );
    match (listed, card) {
        (Some(listed), Some(card)) => listed.with_card(card),
        (Some(listed), None) => listed,
        (None, _) => ConversionEncoderAvailability::unavailable(),
    }
}

async fn listed_encoders(ffmpeg_command: &str) -> Option<ConversionEncoderAvailability> {
    let output = Command::new(ffmpeg_command)
        .arg("-hide_banner")
        .arg("-encoders")
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }

    // 行形如 " A....L libmp3lame  description";第二个空白分隔字段是编码器名。
    let listing = String::from_utf8_lossy(&output.stdout);
    Some(ConversionEncoderAvailability::from_encoder_names(
        listing
            .lines()
            .filter_map(|line| line.split_whitespace().nth(1)),
    ))
}

/// 转换时的 ffmpeg、ffprobe:源是别人给的视频,工具有漏洞也只能读,断网,什么都改不了。读不限在源那一个文件:
/// 播放列表、外挂字幕、附加参数里写的文件哪儿都可能有。
pub(super) fn source_access() -> ToolAccess {
    ToolAccess::reading("/")
}

pub(super) async fn has_audio_stream(path: &Path) -> Option<bool> {
    let ffprobe_command = locate_media_tool(&FFPROBE_TOOL_CANDIDATES).await?;
    let output = tool_confinement::command(ffprobe_command, &source_access())
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    output
        .status
        .success()
        .then(|| !String::from_utf8_lossy(&output.stdout).trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_availability_reports_format_support() {
        let availability = ConversionEncoderAvailability::from_encoder_names([
            "libx264",
            "libmp3lame",
            "flac",
            "libwebp",
            "libsvtav1",
            "libjxl",
        ]);

        assert!(availability.supports_video(VideoTargetFormat::Mp4H264));
        assert!(!availability.supports_video(VideoTargetFormat::MkvH265));
        // 内置编码器目标(mpeg4/gif)只要有 ffmpeg 就可用。
        assert!(availability.supports_video(VideoTargetFormat::AviMpeg4));
        assert!(availability.supports_video(VideoTargetFormat::Gif));
        assert!(availability.supports_audio(AudioTargetFormat::Mp3));
        assert!(availability.supports_audio(AudioTargetFormat::Flac));
        assert!(!availability.supports_audio(AudioTargetFormat::Opus));
        assert!(!availability.supports_audio(AudioTargetFormat::Wav));
        assert!(availability.supports_lossy_image(ImageTargetFormat::Webp));
        assert!(availability.supports_lossy_image(ImageTargetFormat::Avif));
        assert!(availability.supports_lossy_image(ImageTargetFormat::Jxl));
        assert!(availability.supports_lossy_image(ImageTargetFormat::Jpeg));
        assert!(availability.supports_lossy_image(ImageTargetFormat::Gif));
        // 没有 libjxl 时 JXL 目标应不可用。
        let without_jxl = ConversionEncoderAvailability::from_encoder_names(["libx264"]);
        assert!(!without_jxl.supports_lossy_image(ImageTargetFormat::Jxl));
    }

    #[test]
    fn missing_ffmpeg_leaves_only_image_crate_targets() {
        let missing = ConversionEncoderAvailability::unavailable();
        assert!(missing.is_empty());
        assert!(!missing.supports_video(VideoTargetFormat::AviMpeg4));
        assert!(!missing.supports_video(VideoTargetFormat::Gif));
        assert!(!missing.supports_lossy_image(ImageTargetFormat::Gif));
        assert!(missing.supports_lossy_image(ImageTargetFormat::Jpeg));
        assert!(missing.supports_lossy_image(ImageTargetFormat::Png));
    }
}
