//! 转换对话框记住的设置在 `state.sqlite` 里的形态。格式、档位这些枚举存稳定的
//! 字符串键：file-core 改变体名不该悄悄改掉用户磁盘上的数据。

use std::collections::BTreeMap;

use file_core::{
    AudioChannelSpec, AudioTargetFormat, ConversionQualityPreset, ImageTargetFormat, PhotoMetadata,
    VideoRotation, VideoSound, VideoTargetFormat,
};
use serde::{Deserialize, Serialize};

use super::unrecognized_settings::UnrecognizedSettings;
use crate::model::{
    AdvancedChoices, AudioConvertOptions, ConvertDefaults, ConvertPreset, ImageConvertOptions,
    Knob, QualitySelection, ResizeChoice, ResizeSelection, SizeUnit, VideoClip,
    VideoConvertOptions, VideoTarget,
};

const IMAGE_FORMAT_KEYS: [(ImageTargetFormat, &str); 9] = [
    (ImageTargetFormat::Jpeg, "jpeg"),
    (ImageTargetFormat::Png, "png"),
    (ImageTargetFormat::Webp, "webp"),
    (ImageTargetFormat::Avif, "avif"),
    (ImageTargetFormat::Jxl, "jxl"),
    (ImageTargetFormat::Gif, "gif"),
    (ImageTargetFormat::Tiff, "tiff"),
    (ImageTargetFormat::Bmp, "bmp"),
    (ImageTargetFormat::Ico, "ico"),
];
const VIDEO_FORMAT_KEYS: [(VideoTargetFormat, &str); 9] = [
    (VideoTargetFormat::Mp4H264, "mp4_h264"),
    (VideoTargetFormat::Mp4H265, "mp4_h265"),
    (VideoTargetFormat::MkvH265, "mkv_h265"),
    (VideoTargetFormat::MkvAv1, "mkv_av1"),
    (VideoTargetFormat::WebmVp9, "webm_vp9"),
    (VideoTargetFormat::WebmAv1, "webm_av1"),
    (VideoTargetFormat::MovH264, "mov_h264"),
    (VideoTargetFormat::AviMpeg4, "avi_mpeg4"),
    (VideoTargetFormat::Gif, "gif"),
];
const AUDIO_FORMAT_KEYS: [(AudioTargetFormat, &str); 6] = [
    (AudioTargetFormat::Mp3, "mp3"),
    (AudioTargetFormat::M4a, "m4a"),
    (AudioTargetFormat::Opus, "opus"),
    (AudioTargetFormat::Ogg, "ogg"),
    (AudioTargetFormat::Flac, "flac"),
    (AudioTargetFormat::Wav, "wav"),
];
const PRESET_KEYS: [(ConversionQualityPreset, &str); 3] = [
    (ConversionQualityPreset::Low, "low"),
    (ConversionQualityPreset::Medium, "medium"),
    (ConversionQualityPreset::High, "high"),
];
const PHOTO_METADATA_KEYS: [(PhotoMetadata, &str); 2] = [
    (PhotoMetadata::Keep, "keep"),
    (PhotoMetadata::Strip, "strip"),
];
const SIZE_UNIT_KEYS: [(SizeUnit, &str); 3] = [
    (SizeUnit::KiB, "kib"),
    (SizeUnit::MiB, "mib"),
    (SizeUnit::GiB, "gib"),
];
const CHANNEL_KEYS: [(AudioChannelSpec, &str); 2] = [
    (AudioChannelSpec::Keep, "keep"),
    (AudioChannelSpec::Mono, "mono"),
];
const ROTATION_KEYS: [(VideoRotation, &str); 4] = [
    (VideoRotation::None, "none"),
    (VideoRotation::Clockwise, "clockwise"),
    (VideoRotation::HalfTurn, "half_turn"),
    (VideoRotation::CounterClockwise, "counter_clockwise"),
];
const SOUND_KEYS: [(VideoSound, &str); 2] =
    [(VideoSound::Keep, "keep"), (VideoSound::Remove, "remove")];
const UNRECOGNIZED_KEY: &str = "convert_defaults";
/// 视频卡片“只要声音”的目标存 `audio_<音频格式键>`，和视频格式键不会撞。
const SOUND_ONLY_PREFIX: &str = "audio_";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredConvertDefaults {
    pub image: StoredImageConvert,
    pub video: StoredVideoConvert,
    pub audio: StoredAudioConvert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredImageConvert {
    pub format: String,
    pub quality: StoredQuality,
    pub resize: StoredResize,
    /// 照片信息;None = 早先没存过,按保留。
    #[serde(default)]
    pub metadata: Option<String>,
    /// 高级项，键见 `Knob::key`。
    #[serde(default)]
    pub advanced: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredVideoConvert {
    pub format: String,
    pub quality: StoredQuality,
    pub resize: StoredResize,
    pub fps: Option<u32>,
    /// 只要声音时的声道;None = 早先没存过,按保持。
    #[serde(default)]
    pub channels: Option<String>,
    #[serde(default)]
    pub rotation: Option<String>,
    #[serde(default)]
    pub sound: Option<String>,
    #[serde(default)]
    pub advanced: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredAudioConvert {
    pub format: String,
    pub quality: StoredQuality,
    pub channels: String,
    #[serde(default)]
    pub advanced: BTreeMap<String, String>,
}

/// 用户存的一个预设。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredConvertPreset {
    pub name: String,
    pub image: Option<StoredImageConvert>,
    pub video: Option<StoredVideoConvert>,
    pub audio: Option<StoredAudioConvert>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredQuality {
    pub preset: String,
    pub by_target_size: bool,
    /// 目标大小的数字部分。
    pub target_size: String,
    /// None = 早先没存过,按 MiB。
    #[serde(default)]
    pub target_size_unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredResize {
    pub choice: StoredResizeChoice,
    pub long_edge: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StoredResizeChoice {
    Percent(u8),
    LongEdge,
}

impl StoredConvertDefaults {
    pub(crate) fn from_defaults(defaults: &ConvertDefaults) -> Self {
        let ConvertDefaults {
            image,
            video,
            audio,
        } = defaults;
        Self {
            image: StoredImageConvert::from_options(image),
            video: StoredVideoConvert::from_options(video),
            audio: StoredAudioConvert::from_options(audio),
        }
    }

    /// 认不出的键换成默认值，并记为读不懂的设置。
    pub(crate) fn to_defaults(&self, unrecognized: &mut UnrecognizedSettings) -> ConvertDefaults {
        let mut keys = KeyReader { unrecognized };
        ConvertDefaults {
            image: self.image.to_options(&mut keys),
            video: self.video.to_options(&mut keys),
            audio: self.audio.to_options(&mut keys),
        }
    }
}

impl StoredConvertPreset {
    pub(crate) fn from_preset(preset: &ConvertPreset) -> Self {
        Self {
            name: preset.name.clone(),
            image: preset.image.as_ref().map(StoredImageConvert::from_options),
            video: preset.video.as_ref().map(StoredVideoConvert::from_options),
            audio: preset.audio.as_ref().map(StoredAudioConvert::from_options),
        }
    }

    pub(crate) fn to_preset(&self, unrecognized: &mut UnrecognizedSettings) -> ConvertPreset {
        let mut keys = KeyReader { unrecognized };
        ConvertPreset {
            name: self.name.clone(),
            image: self.image.as_ref().map(|image| image.to_options(&mut keys)),
            video: self.video.as_ref().map(|video| video.to_options(&mut keys)),
            audio: self.audio.as_ref().map(|audio| audio.to_options(&mut keys)),
        }
    }
}

impl StoredImageConvert {
    fn from_options(image: &ImageConvertOptions) -> Self {
        Self {
            format: key_of(&IMAGE_FORMAT_KEYS, image.target_format).to_owned(),
            quality: StoredQuality::from_selection(&image.quality),
            resize: StoredResize::from_selection(&image.resize),
            metadata: Some(key_of(&PHOTO_METADATA_KEYS, image.metadata).to_owned()),
            advanced: stored_advanced(&image.advanced),
        }
    }

    fn to_options(&self, keys: &mut KeyReader<'_>) -> ImageConvertOptions {
        let fallback = ImageConvertOptions::default();
        ImageConvertOptions {
            target_format: keys.read(&IMAGE_FORMAT_KEYS, &self.format, fallback.target_format),
            quality: self.quality.to_selection(keys),
            resize: self.resize.to_selection(),
            metadata: match &self.metadata {
                Some(metadata) => keys.read(&PHOTO_METADATA_KEYS, metadata, fallback.metadata),
                None => fallback.metadata,
            },
            advanced: keys.advanced(&self.advanced),
        }
    }
}

impl StoredVideoConvert {
    fn from_options(video: &VideoConvertOptions) -> Self {
        let clip = &video.clip;
        Self {
            format: video_target_key(video.target),
            quality: StoredQuality::from_selection(&video.quality),
            resize: StoredResize::from_selection(&video.resize),
            fps: video.fps_override,
            channels: Some(key_of(&CHANNEL_KEYS, video.channels).to_owned()),
            rotation: (clip.rotation != VideoRotation::None)
                .then(|| key_of(&ROTATION_KEYS, clip.rotation).to_owned()),
            sound: (clip.sound != VideoSound::Keep)
                .then(|| key_of(&SOUND_KEYS, clip.sound).to_owned()),
            advanced: stored_advanced(&video.advanced),
        }
    }

    /// 旋转、去声音只有预设里存着；记住的默认值里没有。
    fn to_options(&self, keys: &mut KeyReader<'_>) -> VideoConvertOptions {
        let fallback = VideoConvertOptions::default();
        VideoConvertOptions {
            target: keys.recognize(video_target_from_key(&self.format), fallback.target),
            quality: self.quality.to_selection(keys),
            resize: self.resize.to_selection(),
            fps_override: self.fps.filter(|fps| *fps > 0),
            channels: match &self.channels {
                Some(channels) => keys.read(&CHANNEL_KEYS, channels, fallback.channels),
                None => fallback.channels,
            },
            clip: VideoClip {
                rotation: match &self.rotation {
                    Some(rotation) => keys.read(&ROTATION_KEYS, rotation, VideoRotation::None),
                    None => VideoRotation::None,
                },
                sound: match &self.sound {
                    Some(sound) => keys.read(&SOUND_KEYS, sound, VideoSound::Keep),
                    None => VideoSound::Keep,
                },
                ..VideoClip::default()
            },
            advanced: keys.advanced(&self.advanced),
        }
    }
}

impl StoredAudioConvert {
    fn from_options(audio: &AudioConvertOptions) -> Self {
        Self {
            format: key_of(&AUDIO_FORMAT_KEYS, audio.target_format).to_owned(),
            quality: StoredQuality::from_selection(&audio.quality),
            channels: key_of(&CHANNEL_KEYS, audio.channels).to_owned(),
            advanced: stored_advanced(&audio.advanced),
        }
    }

    fn to_options(&self, keys: &mut KeyReader<'_>) -> AudioConvertOptions {
        let fallback = AudioConvertOptions::default();
        AudioConvertOptions {
            target_format: keys.read(&AUDIO_FORMAT_KEYS, &self.format, fallback.target_format),
            quality: self.quality.to_selection(keys),
            channels: keys.read(&CHANNEL_KEYS, &self.channels, fallback.channels),
            advanced: keys.advanced(&self.advanced),
        }
    }
}

fn stored_advanced(choices: &AdvancedChoices) -> BTreeMap<String, String> {
    choices
        .iter()
        .map(|(knob, value)| (knob.key().to_owned(), value.to_owned()))
        .collect()
}

impl StoredQuality {
    fn from_selection(quality: &QualitySelection) -> Self {
        Self {
            preset: key_of(&PRESET_KEYS, quality.preset).to_owned(),
            by_target_size: quality.by_target_size,
            target_size: quality.target_size_text.clone(),
            target_size_unit: Some(key_of(&SIZE_UNIT_KEYS, quality.target_size_unit).to_owned()),
        }
    }

    fn to_selection(&self, keys: &mut KeyReader<'_>) -> QualitySelection {
        let fallback = QualitySelection::default();
        QualitySelection {
            preset: keys.read(&PRESET_KEYS, &self.preset, fallback.preset),
            by_target_size: self.by_target_size,
            target_size_text: self.target_size.clone(),
            target_size_unit: match &self.target_size_unit {
                Some(unit) => keys.read(&SIZE_UNIT_KEYS, unit, fallback.target_size_unit),
                None => fallback.target_size_unit,
            },
        }
    }
}

impl StoredResize {
    fn from_selection(resize: &ResizeSelection) -> Self {
        Self {
            choice: match resize.choice {
                ResizeChoice::Percent(percent) => StoredResizeChoice::Percent(percent),
                ResizeChoice::LongEdge => StoredResizeChoice::LongEdge,
            },
            long_edge: resize.long_edge_text.clone(),
        }
    }

    fn to_selection(&self) -> ResizeSelection {
        ResizeSelection {
            choice: match self.choice {
                // 只有 1-100 有意义；越界按原尺寸。
                StoredResizeChoice::Percent(percent) if (1..=100).contains(&percent) => {
                    ResizeChoice::Percent(percent)
                }
                StoredResizeChoice::Percent(_) => ResizeChoice::Percent(100),
                StoredResizeChoice::LongEdge => ResizeChoice::LongEdge,
            },
            long_edge_text: self.long_edge.clone(),
        }
    }
}

struct KeyReader<'a> {
    unrecognized: &'a mut UnrecognizedSettings,
}

impl KeyReader<'_> {
    /// 认不出的项丢掉并记下；值在用的时候查（下拉里没有的不生效，手打的填错了会提示）。
    fn advanced(&mut self, stored: &BTreeMap<String, String>) -> AdvancedChoices {
        let mut choices = AdvancedChoices::default();
        for (key, value) in stored {
            match Knob::from_key(key) {
                Some(knob) => choices.set(knob, value.clone()),
                None => self.recognize(None, ()),
            }
        }
        choices
    }

    fn read<T: Copy>(&mut self, table: &[(T, &str)], key: &str, fallback: T) -> T {
        self.recognize(value_of(table, key), fallback)
    }

    fn recognize<T>(&mut self, value: Option<T>, fallback: T) -> T {
        self.unrecognized
            .value_or_default(UNRECOGNIZED_KEY, value, fallback)
    }
}

fn video_target_key(target: VideoTarget) -> String {
    match target {
        VideoTarget::Video(format) => key_of(&VIDEO_FORMAT_KEYS, format).to_owned(),
        VideoTarget::Audio(format) => {
            format!("{SOUND_ONLY_PREFIX}{}", key_of(&AUDIO_FORMAT_KEYS, format))
        }
    }
}

fn video_target_from_key(key: &str) -> Option<VideoTarget> {
    match key.strip_prefix(SOUND_ONLY_PREFIX) {
        Some(audio_key) => value_of(&AUDIO_FORMAT_KEYS, audio_key).map(VideoTarget::Audio),
        None => value_of(&VIDEO_FORMAT_KEYS, key).map(VideoTarget::Video),
    }
}

fn value_of<T: Copy>(table: &[(T, &str)], key: &str) -> Option<T> {
    table
        .iter()
        .find(|(_, candidate)| *candidate == key)
        .map(|(value, _)| *value)
}

fn key_of<T: Copy + PartialEq>(table: &[(T, &'static str)], value: T) -> &'static str {
    table
        .iter()
        .find(|(candidate, _)| *candidate == value)
        .map(|(_, key)| *key)
        .expect("every variant has a stored key")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_has_a_unique_stored_key() {
        fn assert_unique<T>(table: &[(T, &str)]) {
            let mut keys: Vec<_> = table.iter().map(|(_, key)| *key).collect();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), table.len());
        }
        assert_unique(&IMAGE_FORMAT_KEYS);
        assert_unique(&VIDEO_FORMAT_KEYS);
        assert_unique(&AUDIO_FORMAT_KEYS);
        assert_unique(&PRESET_KEYS);
        assert_unique(&CHANNEL_KEYS);
        assert_unique(&PHOTO_METADATA_KEYS);
        assert_unique(&SIZE_UNIT_KEYS);
        assert_eq!(
            IMAGE_FORMAT_KEYS.len(),
            crate::model::IMAGE_TARGET_FORMATS.len()
        );
        assert_eq!(
            VIDEO_FORMAT_KEYS.len(),
            VideoTarget::all()
                .filter(|target| matches!(target, VideoTarget::Video(_)))
                .count()
        );
        assert_eq!(
            AUDIO_FORMAT_KEYS.len(),
            crate::model::AUDIO_TARGET_FORMATS.len()
        );
    }

    #[test]
    fn stored_defaults_round_trip() {
        let mut defaults = ConvertDefaults::default();
        defaults.image.target_format = ImageTargetFormat::Avif;
        defaults.image.resize.choice = ResizeChoice::LongEdge;
        defaults.image.resize.long_edge_text = "1280".to_owned();
        defaults.image.metadata = PhotoMetadata::Strip;
        defaults.video.target = VideoTarget::Audio(AudioTargetFormat::Flac);
        defaults.video.channels = AudioChannelSpec::Mono;
        defaults.video.quality.by_target_size = true;
        defaults.video.quality.target_size_text = "8".to_owned();
        defaults.video.quality.target_size_unit = SizeUnit::GiB;
        defaults.video.fps_override = Some(30);
        defaults.audio.target_format = AudioTargetFormat::Opus;
        defaults.audio.quality.preset = ConversionQualityPreset::Low;
        defaults.audio.channels = AudioChannelSpec::Mono;

        let json = serde_json::to_string(&StoredConvertDefaults::from_defaults(&defaults))
            .expect("serialize");
        let stored: StoredConvertDefaults = serde_json::from_str(&json).expect("deserialize");
        let mut unrecognized = UnrecognizedSettings::default();
        assert_eq!(stored.to_defaults(&mut unrecognized), defaults);
        assert!(unrecognized.into_keys().is_empty());

        defaults.video.target = VideoTarget::Video(VideoTargetFormat::WebmVp9);
        let stored = StoredConvertDefaults::from_defaults(&defaults);
        assert_eq!(stored.video.format, "webm_vp9");
        let mut unrecognized = UnrecognizedSettings::default();
        assert_eq!(stored.to_defaults(&mut unrecognized), defaults);
    }

    #[test]
    fn presets_round_trip_with_their_advanced_choices_and_rotation() {
        let mut video = VideoConvertOptions::default();
        video.clip.rotation = VideoRotation::Clockwise;
        video.clip.sound = VideoSound::Remove;
        video.advanced.set(Knob::Speed, "slow".to_owned());
        video.advanced.set(Knob::Crop, "640:360".to_owned());
        let preset = ConvertPreset {
            name: "片头".to_owned(),
            image: None,
            video: Some(video),
            audio: None,
        };

        let json =
            serde_json::to_string(&StoredConvertPreset::from_preset(&preset)).expect("serialize");
        let stored: StoredConvertPreset = serde_json::from_str(&json).expect("deserialize");
        let mut unrecognized = UnrecognizedSettings::default();
        assert_eq!(stored.to_preset(&mut unrecognized), preset);
        assert!(unrecognized.into_keys().is_empty());

        let mut newer = stored;
        newer
            .video
            .as_mut()
            .expect("video")
            .advanced
            .insert("hologram".to_owned(), "1".to_owned());
        let mut unrecognized = UnrecognizedSettings::default();
        assert_eq!(newer.to_preset(&mut unrecognized), preset);
        assert_eq!(unrecognized.into_keys(), vec![UNRECOGNIZED_KEY]);
    }

    #[test]
    fn one_off_clip_edits_are_not_stored() {
        let mut defaults = ConvertDefaults::default();
        defaults.video.clip.trim_start_text = "0:10".to_owned();
        let stored = StoredConvertDefaults::from_defaults(&defaults);
        let mut unrecognized = UnrecognizedSettings::default();
        assert_eq!(
            stored.to_defaults(&mut unrecognized).video.clip,
            VideoClip::default()
        );
    }

    #[test]
    fn video_defaults_stored_before_sound_only_targets_still_load() {
        let json = r#"{"format":"mp4_h264","quality":{"preset":"medium","by_target_size":false,"target_size":"1 MiB"},"resize":{"choice":{"percent":100},"long_edge":"1920"},"fps":null}"#;
        let stored: StoredVideoConvert = serde_json::from_str(json).expect("older shape");
        assert_eq!(stored.channels, None);
    }

    #[test]
    fn unknown_keys_fall_back_and_are_reported() {
        let mut stored = StoredConvertDefaults::from_defaults(&ConvertDefaults::default());
        stored.image.format = "heif".to_owned();
        stored.video.resize.choice = StoredResizeChoice::Percent(0);
        stored.audio.quality.preset = "ultra".to_owned();

        let mut unrecognized = UnrecognizedSettings::default();
        assert_eq!(
            stored.to_defaults(&mut unrecognized),
            ConvertDefaults::default()
        );
        assert_eq!(unrecognized.into_keys(), vec![UNRECOGNIZED_KEY]);
    }
}
