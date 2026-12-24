//! 转换格式里视频那一块：目标可以是另一种视频，也可以只要声音；「更多」跟着目标变。截取只在选了一个视频时有：
//! 几段不一样的视频共用一组时间没意义。

use file_core::{ConversionEncoderAvailability, VideoRotation, VideoSound, VideoTargetFormat};
use tondo_ui::{row, text_input, Align, Element};

use super::convert::{
    available_formats, channels_row, channels_summary, choices, control_row, format_row, more_rows,
    muted, quality_rows, resize_rows, resize_summary, section_card, Row,
};
use super::MainShell;
use crate::app::convert::ConvertMessage;
use crate::model::{
    ConvertEdit, MediaSection, Message, SectionEdit, VideoClip, VideoConvertOptions, VideoEdit,
    VideoTarget, FPS_CHOICES,
};

const TRIM_WIDTH: f32 = 110.0;

pub(super) fn video_section(
    section: &MediaSection<VideoConvertOptions>,
    encoders: Option<&ConversionEncoderAvailability>,
) -> Element<MainShell> {
    let options = &section.options;
    let targets: Vec<VideoTarget> = VideoTarget::all().collect();
    let targets = available_formats(&targets, encoders, |encoders, target| {
        target.is_available(encoders)
    });
    let mut rows = vec![format_row(targets, options.target, |target| {
        edit(VideoEdit::Target(target))
    })];
    rows.extend(quality_rows(options, video_edit));

    let mut summary = Vec::new();
    let mut more = Vec::new();
    match options.target {
        VideoTarget::Video(format) => {
            summary.extend(resize_summary(&options.resize));
            summary.extend(options.fps_override.map(|fps| format!("{fps}fps")));
            summary.extend(rotation_label(options.clip.rotation));
            more.extend(resize_rows(
                &options.resize,
                |choice| edit(VideoEdit::Resize(choice)),
                |text| edit(VideoEdit::LongEdge(text)),
            ));
            more.push(fps_row(options.fps_override));
            more.push(rotation_row(options.clip.rotation));
            // GIF 本来没声音。
            if format != VideoTargetFormat::Gif {
                if options.clip.sound == VideoSound::Remove {
                    summary.push(tr!("No sound"));
                }
                more.push(sound_row(options.clip.sound));
            }
        }
        VideoTarget::Audio(_) => {
            summary.extend(channels_summary(options.channels));
            more.push(channels_row(options.channels, |channels| {
                edit(VideoEdit::Channels(channels))
            }));
        }
    }
    if section.sources.paths.len() == 1 {
        summary.extend(trim_summary(&options.clip));
        more.push(trim_row(&options.clip));
    }
    rows.extend(more_rows(section, summary, video_edit, more));
    section_card(tr!("Videos"), section, rows)
}

pub(super) fn video_edit(edit: SectionEdit<VideoEdit>) -> Message {
    Message::Convert(ConvertMessage::Edit(ConvertEdit::Video(edit)))
}

fn edit(edit: VideoEdit) -> Message {
    video_edit(SectionEdit::Options(edit))
}

fn fps_row(selected: Option<u32>) -> Row {
    let options = std::iter::once((None, tr!("Keep")))
        .chain(
            FPS_CHOICES
                .into_iter()
                .map(|fps| (Some(fps), format!("{fps}fps"))),
        )
        .collect();
    control_row(
        tr!("Frame rate"),
        None,
        choices(options, selected, |fps| edit(VideoEdit::Fps(fps))),
    )
}

/// 箭头比「顺时针 90°」短，四段放得下。
fn rotation_label(rotation: VideoRotation) -> Option<String> {
    match rotation {
        VideoRotation::None => None,
        VideoRotation::Clockwise => Some("↻ 90°".to_owned()),
        VideoRotation::HalfTurn => Some("180°".to_owned()),
        VideoRotation::CounterClockwise => Some("↺ 90°".to_owned()),
    }
}

pub(super) fn rotation_row(selected: VideoRotation) -> Row {
    let options = [
        VideoRotation::None,
        VideoRotation::Clockwise,
        VideoRotation::HalfTurn,
        VideoRotation::CounterClockwise,
    ]
    .into_iter()
    .map(|rotation| {
        let label = rotation_label(rotation).unwrap_or_else(|| tr!("Keep"));
        (rotation, label)
    })
    .collect();
    control_row(
        tr!("Rotate"),
        None,
        choices(options, selected, |rotation| {
            edit(VideoEdit::Rotation(rotation))
        }),
    )
}

pub(super) fn sound_row(selected: VideoSound) -> Row {
    let options = vec![
        (VideoSound::Keep, tr!("Keep")),
        (VideoSound::Remove, tr!("Remove")),
    ];
    control_row(
        tr!("Sound"),
        None,
        choices(options, selected, |sound| edit(VideoEdit::Sound(sound))),
    )
}

/// 空着的一头写「开头」「结尾」。
fn trim_summary(clip: &VideoClip) -> Option<String> {
    let start = clip.trim_start_text.trim();
    let end = clip.trim_end_text.trim();
    if start.is_empty() && end.is_empty() {
        return None;
    }
    let or_label = |text: &str, label: String| match text.is_empty() {
        true => label,
        false => text.to_owned(),
    };
    Some(format!(
        "{}–{}",
        or_label(start, tr!("Beginning")),
        or_label(end, tr!("End"))
    ))
}

pub(super) fn trim_row(clip: &VideoClip) -> Row {
    let start = text_input(&clip.trim_start_text)
        .placeholder(tr!("Beginning"))
        .on_change(|shell: &mut MainShell, text| {
            shell.dispatch(edit(VideoEdit::TrimStart(text)));
        })
        .width(TRIM_WIDTH);
    let end = text_input(&clip.trim_end_text)
        .placeholder(tr!("End"))
        .on_change(|shell: &mut MainShell, text| {
            shell.dispatch(edit(VideoEdit::TrimEnd(text)));
        })
        .width(TRIM_WIDTH);
    control_row(
        tr!("Trim"),
        None,
        row![start, muted("–".to_owned()), end]
            .gap(6.0)
            .align(Align::Center),
    )
}

impl std::fmt::Display for crate::model::VideoTarget {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Video(format) => format.fmt(formatter),
            Self::Audio(format) => formatter.write_str(&tr!("%1 (sound only)", format)),
        }
    }
}
