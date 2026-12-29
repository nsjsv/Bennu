//! Tondo 画的视频：停靠栏里画面在上、名字和播放键在下；预览窗口里画面铺满，播放条浮在底下。播到哪、在不在放在
//! 引擎里（`engine/video.rs`）。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bennu_localization::{format_duration, tr};
use bennu_theme::icons::IconSymbol;
use tondo_ui::keyboard::KeyInput;
use tondo_ui::{
    choice_button, column, come_and_go, container, fill, fitted, gestures, hover_overlay, icon,
    icon_button, layers, menu_item, paragraph, row, slider, space, swap, text, tooltip, video,
    Align, Element, KeyAction, Length, TextSize, Tone,
};

use crate::audio_track_text::fact_line;
use crate::engine::video_fullscreen::FULLSCREEN_IDLE;
use crate::media_controls::end_action_icon;
use crate::preview::{VideoPreviewDetails, VideoPreviewPlayback, VideoPreviewPlaybackStatus};
use crate::preview_message::PreviewMessage;
use crate::tondo_media::{
    choice_face, info_card, media_key_action, media_stack, progress_slider, resting_progress,
    speed_button, transport, Transport, BAR_MAX_WIDTH, INFO_GAP, TRANSPORT_GAP,
};
use crate::tondo_panel::{floating_bar, PreviewHost};
use crate::tondo_scrub;
use crate::video_preview_panel::video_end_action_label;
use crate::video_surface::VideoPicture;
use crate::video_track_text::{
    audio_track_label, subtitle_label, video_info_rows, video_summary_facts,
};

/// 小画面最多放大到两倍，再大就糊了。
const MAX_VIDEO_UPSCALE: f32 = 2.0;
/// 探测不到画面尺寸时按 16:9 占位。
const FALLBACK_VIDEO_SIZE: (f32, f32) = (1280.0, 720.0);
/// 播放条里面留多少。
const BAR_PADDING: f32 = 10.0;
/// 音量条多宽。
const VOLUME_WIDTH: f32 = 96.0;

fn display_size(details: &VideoPreviewDetails) -> (f32, f32) {
    details
        .probe
        .video
        .as_ref()
        .map_or(FALLBACK_VIDEO_SIZE, |video| {
            let (width, height) = video.display_size();
            (width as f32, height as f32)
        })
}

/// 播到哪、一共多长（不知道时没有）。
fn progress_of(
    details: &VideoPreviewDetails,
    playback: Option<&VideoPreviewPlayback>,
) -> (Duration, Option<Duration>) {
    (
        playback.map_or(Duration::ZERO, |playback| playback.position),
        playback
            .and_then(|playback| playback.duration)
            .or(details.probe.duration),
    )
}

/// 正放着的那一帧；头一帧比名字、按钮晚到一点，淡入。
fn moving_picture<H: PreviewHost>(picture: Option<&Arc<VideoPicture>>) -> Element<H> {
    let content: Element<H> = match picture {
        Some(picture) => video(picture.frame().clone())
            .width(fill())
            .height(fill())
            .into(),
        None => space(fill(), fill()).into(),
    };
    swap(content.key(picture.is_some())).fading_in().into()
}

/// 停靠栏里的一段视频：画面按比例放（最多放大两倍），第一帧到之前按探测到的显示尺寸占位，帧到了不跳。
/// 单击画面交给引擎判定（要等一会儿看是不是双击全屏）；没有音轨、字幕菜单和信息层，那些在空格窗口里。
pub(crate) fn video_dock<H: PreviewHost>(
    host: &H,
    path: &Path,
    details: &VideoPreviewDetails,
    picture: Option<&Arc<VideoPicture>>,
) -> Element<H> {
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
    let below = column![info, dock_controls(host, path, details)]
        .gap(TRANSPORT_GAP)
        .width(fill());
    media_stack(dock_screen(details, picture), below)
}

/// 画廊中间的一段视频：和停靠栏一样，名字已经在它下面写着，不再写一遍。`framed` 包着画面。
pub(crate) fn video_in_gallery<H: PreviewHost>(
    host: &H,
    path: &Path,
    details: &VideoPreviewDetails,
    picture: Option<&Arc<VideoPicture>>,
    framed: impl FnOnce(Element<H>) -> Element<H>,
) -> Element<H> {
    let screen = framed(dock_screen(details, picture));
    media_stack(screen, dock_controls(host, path, details))
}

/// 停靠栏、画廊里的画面。
fn dock_screen<H: PreviewHost>(
    details: &VideoPreviewDetails,
    picture: Option<&Arc<VideoPicture>>,
) -> Element<H> {
    let (width, height) = display_size(details);
    // 点画面也拿到键盘（外面那块够不着这一下）。
    let frame = gestures(fitted(moving_picture(picture), width, height).height(Length::Shrink))
        .on_press(|host: &mut H, _, _| {
            host.dispatch_preview(PreviewMessage::VideoPreviewSurfacePressed)
        })
        .on_key(media_key_action);
    container(Element::from(frame).keyboard_target())
        .width(fill())
        .height(Length::Shrink)
        .max_height(height * MAX_VIDEO_UPSCALE)
        .into()
}

/// 停靠栏、画廊里画面下面的进度和按钮。
fn dock_controls<H: PreviewHost>(
    host: &H,
    path: &Path,
    details: &VideoPreviewDetails,
) -> Element<H> {
    let engine = host.preview_engine();
    let playback = engine
        .video_preview
        .as_ref()
        .filter(|playback| playback.path.as_path() == path);
    let settings = engine.media_settings;
    let (position, duration) = progress_of(details, playback);
    transport(
        host,
        Transport {
            position,
            duration,
            playing: playback
                .is_some_and(|playback| playback.status == VideoPreviewPlaybackStatus::Playing),
            toggle: PreviewMessage::VideoPreviewPlaybackToggled,
            end_action: settings.end_action,
            end_action_label: video_end_action_label(settings.end_action),
            speed: settings.speed,
            volume: settings.volume,
        },
        video_progress(position, duration, playback),
    )
}

/// 预览窗口（和全屏）里的一段视频：画面铺满、按比例放进窗口正中；播放条浮在画面下面，指针一动浮出来、停一会儿
/// 淡掉，暂停着、拖着进度条、菜单开着时一直在。单击画面交给引擎判定（单击播放暂停、双击全屏），
/// 按 I 开关信息层。
pub(crate) fn video_window<H: PreviewHost>(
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
    let (width, height) = display_size(details);
    let screen = gestures(fitted(moving_picture(picture), width, height))
        .on_press(|host: &mut H, _, _| {
            host.dispatch_preview(PreviewMessage::VideoPreviewSurfacePressed)
        })
        .on_key(video_window_key);
    let screen = Element::from(screen).keyboard_target();
    // 画面四周是黑的，窗口比画面宽、高时不露出一圈灰。
    let screen = container(screen)
        .background(Tone::Backstage)
        .width(fill())
        .height(fill());
    let informed = playback.is_some_and(|playback| playback.info_visible);
    let info = informed.then(|| info_card(video_info_rows(details)));
    let screen = layers(vec![screen.into(), come_and_go(info).into()]);
    let (position, duration) = progress_of(details, playback);
    let playing =
        playback.is_some_and(|playback| playback.status == VideoPreviewPlaybackStatus::Playing);
    let keep = !playing || playback.is_some_and(|playback| playback.seek_drag.is_some());
    let bar = floating_bar(window_controls(host, details, playback))
        .padding(BAR_PADDING)
        .width(fill())
        .max_width(BAR_MAX_WIDTH);
    // 全屏时（预览窗口全屏，或停靠栏的视频铺满主窗口）停 2 秒就连光标一起藏，窗口里照平常
    // 停一会儿收条。
    let fullscreen = engine.video_fullscreen.is_some();
    let overlay = hover_overlay(screen.width(fill()).height(fill()), bar)
        .keep(keep)
        .hide_pointer(fullscreen)
        .resting(resting_progress(position, duration));
    if fullscreen {
        overlay.idle(FULLSCREEN_IDLE).into()
    } else {
        overlay.into()
    }
}

/// 窗口里的播放条：上面一行「播放 时间 … 播完怎么办 倍速 信息 字幕 音轨」，下面进度条和音量。
fn window_controls<H: PreviewHost>(
    host: &H,
    details: &VideoPreviewDetails,
    playback: Option<&VideoPreviewPlayback>,
) -> Element<H> {
    let settings = host.preview_engine().media_settings;
    let (position, duration) = progress_of(details, playback);
    let playing =
        playback.is_some_and(|playback| playback.status == VideoPreviewPlaybackStatus::Playing);
    let (symbol, says) = match playing {
        true => (IconSymbol::Pause, tr!("Pause")),
        false => (IconSymbol::Play, tr!("Play")),
    };
    let play = icon_button(host.symbol(symbol)).on_press(|host: &mut H| {
        host.dispatch_preview(PreviewMessage::VideoPreviewPlaybackToggled)
    });
    let play = tooltip(play, says);
    let time = text(format!(
        "{} / {}",
        format_duration(position),
        duration.map_or_else(|| "--:--".to_owned(), format_duration)
    ))
    .size(TextSize::Caption);
    let end_action = tooltip(
        icon_button(host.symbol(end_action_icon(settings.end_action)))
            .on_press(|host: &mut H| host.dispatch_preview(PreviewMessage::MediaEndActionCycled)),
        video_end_action_label(settings.end_action),
    );
    let info_shown = playback.is_some_and(|playback| playback.info_visible);
    let info = tooltip(
        icon_button(host.symbol(IconSymbol::Info))
            .toggled(info_shown)
            .on_press(|host: &mut H| {
                host.dispatch_preview(PreviewMessage::VideoPreviewInfoToggled)
            }),
        tr!("Info"),
    );
    let mut top: Vec<Element<H>> = vec![
        play.into(),
        time.into(),
        space(fill(), 0.0).into(),
        end_action.into(),
        speed_button(settings.speed),
        info.into(),
    ];
    if !details.subtitles.is_empty() {
        let chosen = playback.and_then(|playback| playback.subtitle.choice());
        let labels: Vec<String> = details.subtitles.iter().map(subtitle_label).collect();
        top.push(
            choice_button(
                choice_face(icon(host.symbol(IconSymbol::Captions))),
                move |_: &H| {
                    std::iter::once((tr!("No Subtitles"), None))
                        .chain(
                            labels
                                .iter()
                                .cloned()
                                .enumerate()
                                .map(|(index, label)| (label, Some(index))),
                        )
                        .map(|(label, choice)| {
                            menu_item(label).checked(chosen == choice).on_press(
                                move |host: &mut H| {
                                    host.dispatch_preview(
                                        PreviewMessage::VideoPreviewSubtitleSelected(choice),
                                    )
                                },
                            )
                        })
                        .collect()
                },
            )
            .into(),
        );
    }
    if details.probe.audio_tracks.len() > 1 {
        let current = playback.map_or(0, |playback| playback.audio_track);
        let tracks: Vec<(usize, String)> = details
            .probe
            .audio_tracks
            .iter()
            .map(|track| (track.ordinal, audio_track_label(track)))
            .collect();
        top.push(
            choice_button(
                choice_face(icon(host.symbol(IconSymbol::AudioLines))),
                move |_: &H| {
                    tracks
                        .iter()
                        .cloned()
                        .map(|(ordinal, label)| {
                            menu_item(label).checked(ordinal == current).on_press(
                                move |host: &mut H| {
                                    host.dispatch_preview(
                                        PreviewMessage::VideoPreviewAudioTrackSelected(ordinal),
                                    )
                                },
                            )
                        })
                        .collect()
                },
            )
            .into(),
        );
    }
    let progress = video_progress(position, duration, playback);
    let volume = row![
        icon(host.symbol(IconSymbol::Volume2)),
        container(slider(0.0..=1.0, f64::from(settings.volume)).on_change(
            |host: &mut H, value| {
                host.dispatch_preview(PreviewMessage::MediaVolumeChanged(value as f32))
            }
        ))
        .width(VOLUME_WIDTH)
        .named(tr!("Volume")),
    ]
    .gap(6.0)
    .align(Align::Center);
    column![
        tondo_ui::row(top)
            .gap(4.0)
            .align(Align::Center)
            .width(fill()),
        row![container(progress).width(fill()), volume]
            .gap(14.0)
            .align(Align::Center)
            .width(fill()),
    ]
    .gap(6.0)
    .width(fill())
    .into()
}

/// 预览窗口里的视频多一个 I：开关信息层。
fn video_window_key<H: PreviewHost>(input: &KeyInput) -> Option<KeyAction<H>> {
    let modifiers = input.modifiers;
    let plain = !(modifiers.ctrl || modifiers.alt || modifiers.logo);
    if plain && matches!(input.text.as_deref(), Some("i" | "I")) {
        return Some(Box::new(|host: &mut H| {
            host.dispatch_preview(PreviewMessage::VideoPreviewInfoToggled)
        }));
    }
    media_key_action(input)
}

fn video_progress<H: PreviewHost>(
    position: Duration,
    duration: Option<Duration>,
    playback: Option<&VideoPreviewPlayback>,
) -> Element<H> {
    let progress = progress_slider(
        position,
        duration,
        PreviewMessage::VideoPreviewSeekRequested,
        PreviewMessage::VideoPreviewSeekCommitted,
    );
    let progress: Element<H> = match duration {
        Some(_) => tondo_scrub::with_pictures(progress, playback).into(),
        // 不知道一共多长，指针那里是几秒说不准。
        None => progress.into(),
    };
    container(progress)
        .width(fill())
        .named(tr!("Playback Position"))
        .into()
}
