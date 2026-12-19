//! Tondo 画的停靠栏音频、视频：封面或画面在上，名字、参数、进度条和一行按钮在下，控件不盖在画面上。
//! 和 iced 版（`docked_media_panel`）看的是同一份状态：播到哪、在不在放在引擎里，倍速、音量、播完怎么办在媒体设置里。
//! 下面那块先排，剩下的高再给封面按比例放（`Length::Shrink`），窄而矮的格子里也挤不掉播放键。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bennu_localization::format_duration;
use bennu_theme::icons::IconSymbol;
use iced::widget::image::Handle as ImageHandle;
use tondo_ui::keyboard::{Key, KeyInput};
use tondo_ui::{
    column, container, fill, fitted, gestures, icon, icon_button, image, menu_button, menu_item,
    paragraph, row, slider, space, text, tooltip, video, Align, Element, KeyAction, Length,
    TextSize, Tone,
};

use crate::audio_preview_panel::{
    audio_end_action_label, audio_is_starting_or_playing, file_summary, status_line,
};
use crate::audio_track_text::{fact_line, track_subtitle, track_title};
use crate::media_controls::end_action_icon;
use crate::preview::{AudioPreviewDetails, VideoPreviewDetails, VideoPreviewPlaybackStatus};
use crate::preview_config::{MediaEndAction, PlaybackSpeed};
use crate::preview_message::{MediaKeyCommand, PreviewMessage};
use crate::tondo_panel::PreviewHost;
use crate::video_preview_panel::video_end_action_label;
use crate::video_surface::VideoPicture;
use crate::video_track_text::video_summary_facts;

/// 封面最大多大（逻辑像素），和 iced 版一样。
const COVER_MAX_EDGE: f32 = 280.0;
/// 没有封面时那个音符多大。
const NO_COVER_ICON_EDGE: f32 = 48.0;
const INFO_GAP: f32 = 6.0;
/// 名字、参数和进度条之间。
const TRANSPORT_GAP: f32 = 14.0;
/// 封面和下面那块之间。
const MEDIA_GAP: f32 = 16.0;
/// 快进快退一下多少：和 iced 版一样，按着 Shift 走得远。
const SHORT_SEEK: Duration = Duration::from_secs(5);
const LONG_SEEK: Duration = Duration::from_secs(30);
const VOLUME_STEP: f32 = 0.05;
/// 小画面最多放大到两倍，再大就糊了（和 iced 版一样）。
const MAX_VIDEO_UPSCALE: f32 = 2.0;
/// 探测不到画面尺寸时按 16:9 占位。
const FALLBACK_VIDEO_SIZE: (f32, f32) = (1280.0, 720.0);

/// 停靠栏里的一首歌。
pub(crate) fn audio_dock<H: PreviewHost>(
    host: &H,
    path: &Path,
    details: &AudioPreviewDetails,
    cover: Option<&ImageHandle>,
) -> Element<H> {
    let engine = host.preview_engine();
    let playback = engine
        .audio_preview
        .as_ref()
        .filter(|playback| playback.path.as_path() == path);
    let settings = engine.media_settings;
    let artwork: Element<H> = match cover.and_then(|handle| host.picture(handle)) {
        Some(picture) => {
            let (width, height) = (picture.width() as f32, picture.height() as f32);
            container(fitted(
                image(picture).width(fill()).height(fill()),
                width,
                height,
            ))
            .width(fill())
            .height(Length::Shrink)
            .max_height(COVER_MAX_EDGE)
            .into()
        }
        // 没有封面（或者还在换）：只占一个图标的地方，不空出一大块。
        None => icon(host.symbol(IconSymbol::Music))
            .size(NO_COVER_ICON_EDGE)
            .tone(Tone::Muted)
            .into(),
    };
    let tags = &details.probe.tags;
    let mut info: Vec<Element<H>> = vec![paragraph(track_title(path, tags))
        .size(TextSize::Title)
        .align(Align::Center)
        .into()];
    if let Some(subtitle) = track_subtitle(tags) {
        info.push(paragraph(subtitle).align(Align::Center).into());
    }
    info.push(
        paragraph(file_summary(&details.probe.stream, details.len))
            .tone(Tone::Muted)
            .align(Align::Center)
            .into(),
    );
    if let Some(status) = playback.and_then(status_line) {
        info.push(
            paragraph(status)
                .tone(Tone::Muted)
                .align(Align::Center)
                .into(),
        );
    }
    let controls = transport(
        host,
        Transport {
            position: playback.map_or(Duration::ZERO, |playback| playback.position),
            duration: details.probe.duration,
            playing: playback.is_some_and(audio_is_starting_or_playing),
            toggle: PreviewMessage::AudioPreviewPlaybackToggled,
            seek: PreviewMessage::AudioPreviewSeekRequested,
            seek_committed: PreviewMessage::AudioPreviewSeekCommitted,
            end_action: settings.end_action,
            end_action_label: audio_end_action_label(settings.end_action),
            speed: settings.speed,
            volume: settings.volume,
        },
    );
    let below = column![
        column(info)
            .gap(INFO_GAP)
            .align(Align::Center)
            .width(fill()),
        controls,
    ]
    .gap(TRANSPORT_GAP)
    .width(fill());
    media_stack(artwork, below)
}

/// 停靠栏里的一段视频：画面按比例放（最多放大两倍），第一帧到之前按探测到的显示尺寸占位，帧到了不跳。
/// 单击画面交给引擎判定（要等一会儿看是不是双击全屏）；没有音轨、字幕菜单和信息层，那些在空格窗口里。
pub(crate) fn video_dock<H: PreviewHost>(
    host: &H,
    path: &Path,
    details: &VideoPreviewDetails,
    picture: Option<&Arc<VideoPicture>>,
) -> Element<H> {
    let engine = host.preview_engine();
    let playback = engine
        .video_preview
        .as_ref()
        .filter(|playback| playback.path.as_path() == path);
    let settings = engine.media_settings;
    let (width, height) = details
        .probe
        .video
        .as_ref()
        .map_or(FALLBACK_VIDEO_SIZE, |video| {
            let (width, height) = video.display_size();
            (width as f32, height as f32)
        });
    let content: Element<H> = match picture {
        Some(picture) => video(picture.frame().clone())
            .width(fill())
            .height(fill())
            .into(),
        None => space(fill(), fill()).into(),
    };
    // 点画面也拿到键盘（外面那块够不着这一下）。
    let frame = gestures(fitted(content, width, height))
        .on_press(|host: &mut H, _, _| {
            host.dispatch_preview(PreviewMessage::VideoPreviewSurfacePressed)
        })
        .on_key(media_key_action);
    let screen = container(frame)
        .width(fill())
        .height(Length::Shrink)
        .max_height(height * MAX_VIDEO_UPSCALE);
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let info = column![
        paragraph(name).size(TextSize::Title).align(Align::Center),
        paragraph(fact_line(video_summary_facts(details)))
            .tone(Tone::Muted)
            .align(Align::Center),
    ]
    .gap(INFO_GAP)
    .align(Align::Center)
    .width(fill());
    let controls = transport(
        host,
        Transport {
            position: playback.map_or(Duration::ZERO, |playback| playback.position),
            duration: playback
                .and_then(|playback| playback.duration)
                .or(details.probe.duration),
            playing: playback
                .is_some_and(|playback| playback.status == VideoPreviewPlaybackStatus::Playing),
            toggle: PreviewMessage::VideoPreviewPlaybackToggled,
            seek: PreviewMessage::VideoPreviewSeekRequested,
            seek_committed: PreviewMessage::VideoPreviewSeekCommitted,
            end_action: settings.end_action,
            end_action_label: video_end_action_label(settings.end_action),
            speed: settings.speed,
            volume: settings.volume,
        },
    );
    let below = column![info, controls].gap(TRANSPORT_GAP).width(fill());
    media_stack(screen, below)
}

/// 画面（封面）在上、下面那块在下，整块在格子里正中；点一下拿到键盘：回车播放暂停、左右快退快进、上下音量、
/// [ ] 倍速、F 全屏（音频不管 F）。
fn media_stack<H: PreviewHost>(
    media: impl Into<Element<H>>,
    below: impl Into<Element<H>>,
) -> Element<H> {
    let stack = column![media.into(), below.into()]
        .gap(MEDIA_GAP)
        .align(Align::Center)
        .width(fill());
    gestures(container(stack).center().width(fill()).height(fill()))
        .on_key(media_key_action)
        .into()
}

fn media_key_action<H: PreviewHost>(input: &KeyInput) -> Option<KeyAction<H>> {
    let command = media_key(input)?;
    Some(Box::new(move |host: &mut H| {
        host.dispatch_preview(PreviewMessage::MediaKey(command))
    }))
}

/// 停靠栏里的媒体键：和 iced 版一样，没有信息层（I）；F 是视频全屏，音频没有全屏，交了引擎也不管。
fn media_key(input: &KeyInput) -> Option<MediaKeyCommand> {
    let modifiers = input.modifiers;
    if modifiers.ctrl || modifiers.alt || modifiers.logo {
        return None;
    }
    let step = if modifiers.shift {
        LONG_SEEK
    } else {
        SHORT_SEEK
    };
    let text = input.text.as_deref().map(str::to_ascii_lowercase);
    Some(match (input.key, text.as_deref()) {
        (Key::Enter, _) if !modifiers.shift => MediaKeyCommand::TogglePlayback,
        (Key::Right, _) => MediaKeyCommand::SeekForward(step),
        (Key::Left, _) => MediaKeyCommand::SeekBackward(step),
        (Key::Up, _) if !modifiers.shift => MediaKeyCommand::ChangeVolume(VOLUME_STEP),
        (Key::Down, _) if !modifiers.shift => MediaKeyCommand::ChangeVolume(-VOLUME_STEP),
        (Key::Backspace, _) => MediaKeyCommand::NormalSpeed,
        (_, Some("[")) => MediaKeyCommand::SlowDown,
        (_, Some("]")) => MediaKeyCommand::SpeedUp,
        (_, Some("f")) => MediaKeyCommand::ToggleFullscreen,
        _ => return None,
    })
}

/// 进度条、两端的时间、「播完怎么办、倍速 | 播放 | 音量」一行；音频、视频只是交的消息不同。
pub(crate) struct Transport {
    pub(crate) position: Duration,
    pub(crate) duration: Option<Duration>,
    pub(crate) playing: bool,
    pub(crate) toggle: PreviewMessage,
    pub(crate) seek: fn(f32) -> PreviewMessage,
    pub(crate) seek_committed: PreviewMessage,
    pub(crate) end_action: MediaEndAction,
    /// 窄栏里播完按钮只有图标，全名放提示里。
    pub(crate) end_action_label: String,
    pub(crate) speed: PlaybackSpeed,
    pub(crate) volume: f32,
}

pub(crate) fn transport<H: PreviewHost>(host: &H, transport: Transport) -> Element<H> {
    // 时长不知道时按「已播 + 1 秒」给进度条一个范围，和 iced 版一样。
    let duration = transport
        .duration
        .map_or(transport.position.as_secs_f64() + 1.0, |duration| {
            duration.as_secs_f64()
        })
        .max(1.0);
    let position = transport.position.as_secs_f64().min(duration);
    let seek = transport.seek;
    let committed = transport.seek_committed;
    let progress = slider(0.0..=duration, position)
        .on_change(move |host: &mut H, value| host.dispatch_preview(seek(value as f32)))
        .on_release(move |host: &mut H| host.dispatch_preview(committed.clone()));
    let caption = |words: String| text(words).size(TextSize::Caption).tone(Tone::Muted);
    let times = row![
        caption(format_duration(transport.position)),
        space(fill(), 0.0),
        caption(
            transport
                .duration
                .map_or_else(|| "--:--".to_owned(), format_duration)
        ),
    ]
    .width(fill());
    let end_action = tooltip(
        icon_button(host.symbol(end_action_icon(transport.end_action)))
            .on_press(|host: &mut H| host.dispatch_preview(PreviewMessage::MediaEndActionCycled)),
        transport.end_action_label,
    );
    let current = transport.speed;
    let speed = menu_button(text(current.label()).tone(Tone::Muted), move |_: &H| {
        PlaybackSpeed::STEPS
            .into_iter()
            .map(|speed| {
                menu_item(speed.label())
                    .checked(speed == current)
                    .on_press(move |host: &mut H| {
                        host.dispatch_preview(PreviewMessage::MediaSpeedSelected(speed))
                    })
            })
            .collect()
    });
    let toggle = transport.toggle;
    let play = icon_button(host.symbol(if transport.playing {
        IconSymbol::Pause
    } else {
        IconSymbol::Play
    }))
    .on_press(move |host: &mut H| host.dispatch_preview(toggle.clone()));
    let volume = row![
        icon(host.symbol(IconSymbol::Volume2)).tone(Tone::Muted),
        slider(0.0..=1.0, f64::from(transport.volume)).on_change(|host: &mut H, value| {
            host.dispatch_preview(PreviewMessage::MediaVolumeChanged(value as f32))
        }),
    ]
    .gap(6.0)
    .align(Align::Center)
    .width(fill());
    // 左右两格一样宽，播放键才在正中。
    let buttons = row![
        container(row![end_action, speed].align(Align::Center))
            .width(fill())
            .align_x(Align::Start),
        play,
        container(volume).width(fill()),
    ]
    .gap(8.0)
    .align(Align::Center)
    .width(fill());
    column![progress, times, buttons]
        .gap(4.0)
        .width(fill())
        .into()
}
