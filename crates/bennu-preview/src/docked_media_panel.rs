//! 侧边面板的视频、音频：画面或封面在上，下面是名字、一行参数、进度条和一行按钮，控件不盖在
//! 画面上。没有音轨/字幕菜单、信息层、全屏按钮、波形和歌词——这些在空格窗口里。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bennu_localization::format_duration;
use bennu_theme::controls::{icon_button_style, slider, tooltip, tooltip_bubble};
use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};
use bennu_theme::styles::{muted_text_color, transparent_button_style};
use bennu_theme::typography::{BOLD, CAPTION_SIZE, TITLE_SIZE};
use iced::alignment::Horizontal;
use iced::widget::{button, column, container, image, mouse_area, row, Space};
use iced::{Alignment, Element, Length, Size};

use crate::audio_preview_panel::{
    audio_end_action_label, audio_is_starting_or_playing, info_column,
};
use crate::audio_track_text::fact_line;
use crate::docked_media_layout::docked_media_stack;
use crate::media_controls::{
    end_action_icon, speed_menu_button, AUDIO_PROGRESS_SLIDER_STEP_SECONDS,
    AUDIO_VOLUME_SLIDER_STEP,
};
use crate::media_keys::docked_media_keys;
use crate::panel_text::readable_text;
use crate::preview::{
    AudioPreviewDetails, AudioPreviewPlayback, VideoMenu, VideoPreviewDetails,
    VideoPreviewPlayback, VideoPreviewPlaybackStatus,
};
use crate::preview_config::{MediaEndAction, MediaPlaybackSettings, PlaybackSpeed};
use crate::preview_message::PreviewMessage;
use crate::scrub_preview::{scrub_preview, ScrubPreview};
use crate::video_preview_panel::video_end_action_label;
use crate::video_surface::{video_surface, VideoPicture};
use crate::video_track_text::video_summary_facts;

/// 小画面最多放大到两倍，再大就糊了。
const MAX_VIDEO_UPSCALE: f32 = 2.0;
/// 没有画面流（探测不到尺寸）时按 16:9 占位。
const FALLBACK_VIDEO_SIZE: Size = Size::new(1280.0, 720.0);
const COVER_MAX_EDGE: f32 = 280.0;
/// 没有封面时只占一个图标的地方，不空出一大块。
const NO_COVER_EDGE: f32 = 96.0;
const NO_COVER_ICON_EDGE: f32 = 48.0;
const INFO_SPACING: f32 = 6.0;
/// 名字参数和进度条之间。
const TRANSPORT_GAP: f32 = 14.0;
const PLAY_BUTTON_EDGE: f32 = 40.0;
const PLAY_ICON_EDGE: f32 = 18.0;
const SMALL_ICON_EDGE: f32 = 16.0;

pub(crate) fn docked_video_panel<Message>(
    path: &Path,
    picture: Option<&Arc<VideoPicture>>,
    details: &VideoPreviewDetails,
    playback: Option<&VideoPreviewPlayback>,
    media_settings: MediaPlaybackSettings,
) -> Element<'static, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    let playback = playback.filter(|playback| playback.path.as_path() == path);
    // 第一帧到之前按探测到的显示尺寸占位，帧到了不跳。
    let largest = details
        .probe
        .video
        .as_ref()
        .map_or(FALLBACK_VIDEO_SIZE, |video| {
            let (width, height) = video.display_size();
            Size::new(width as f32, height as f32) * MAX_VIDEO_UPSCALE
        });
    let frame: Element<'static, Message> = match picture {
        Some(picture) => video_surface(Arc::clone(picture)),
        None => Space::new().width(Length::Fill).height(Length::Fill).into(),
    };
    // 单击播放/暂停、双击全屏：判定交给引擎（要等一会儿看有没有第二下）。
    let frame =
        mouse_area(frame).on_press(Message::from(PreviewMessage::VideoPreviewSurfacePressed));

    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let info = column![
        readable_text(name)
            .size(TITLE_SIZE)
            .font(BOLD)
            .align_x(Horizontal::Center),
        readable_text(fact_line(video_summary_facts(details)))
            .style(muted_text)
            .align_x(Horizontal::Center),
    ]
    .spacing(INFO_SPACING)
    .width(Length::Fill)
    .align_x(Alignment::Center);

    let status = playback.map(|playback| playback.status);
    let duration = playback
        .and_then(|playback| playback.duration)
        .or(details.probe.duration);
    let transport = docked_transport(DockedTransport {
        position: playback.map_or(Duration::ZERO, |playback| playback.position),
        duration,
        scrub: ScrubPreview::for_video(playback, duration),
        playing: status == Some(VideoPreviewPlaybackStatus::Playing),
        toggle: PreviewMessage::VideoPreviewPlaybackToggled,
        seek: PreviewMessage::VideoPreviewSeekRequested,
        seek_committed: PreviewMessage::VideoPreviewSeekCommitted,
        end_action: media_settings.end_action,
        end_action_label: video_end_action_label(media_settings.end_action),
        speed: media_settings.speed,
        speed_menu_open: playback
            .is_some_and(|playback| playback.open_menu == Some(VideoMenu::Speed)),
        volume: media_settings.volume,
    });
    docked_media_keys(docked_media_stack(
        frame,
        largest,
        column![info, transport].spacing(TRANSPORT_GAP),
    ))
}

pub(crate) fn docked_audio_panel<Message>(
    path: &Path,
    details: &AudioPreviewDetails,
    cover: Option<&image::Handle>,
    playback: Option<&AudioPreviewPlayback>,
    media_settings: MediaPlaybackSettings,
) -> Element<'static, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    let playback = playback.filter(|playback| playback.path.as_path() == path);
    let (artwork, largest): (Element<'static, Message>, Size) = match cover {
        Some(handle) => (
            image(handle.clone())
                .content_fit(iced::ContentFit::Cover)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            Size::new(COVER_MAX_EDGE, COVER_MAX_EDGE),
        ),
        None => (
            container(themed_icon(
                IconSymbol::Music,
                IconTone::Normal,
                NO_COVER_ICON_EDGE,
            ))
            .center(Length::Fill)
            .into(),
            Size::new(NO_COVER_EDGE, NO_COVER_EDGE),
        ),
    };
    let transport = docked_transport(DockedTransport {
        position: playback.map_or(Duration::ZERO, |playback| playback.position),
        duration: details.probe.duration,
        scrub: None,
        playing: playback.is_some_and(audio_is_starting_or_playing),
        toggle: PreviewMessage::AudioPreviewPlaybackToggled,
        seek: PreviewMessage::AudioPreviewSeekRequested,
        seek_committed: PreviewMessage::AudioPreviewSeekCommitted,
        end_action: media_settings.end_action,
        end_action_label: audio_end_action_label(media_settings.end_action),
        speed: media_settings.speed,
        speed_menu_open: playback.is_some_and(|playback| playback.speed_menu_open),
        volume: media_settings.volume,
    });
    docked_media_keys(docked_media_stack(
        artwork,
        largest,
        column![
            info_column(path, details, playback, Horizontal::Center),
            transport
        ]
        .spacing(TRANSPORT_GAP),
    ))
}

/// 进度条、两端的时间、「播完方式、倍速 | 播放 | 音量」一行；音频、视频只是发的消息不同。
struct DockedTransport {
    position: Duration,
    duration: Option<Duration>,
    /// 进度条上方浮出的缩略图和时间：只有视频有。
    scrub: Option<ScrubPreview>,
    playing: bool,
    toggle: PreviewMessage,
    seek: fn(f32) -> PreviewMessage,
    seek_committed: PreviewMessage,
    end_action: MediaEndAction,
    /// 窄栏里播完按钮只有图标，全名放提示里。
    end_action_label: String,
    speed: PlaybackSpeed,
    speed_menu_open: bool,
    volume: f32,
}

fn docked_transport<Message>(transport: DockedTransport) -> Element<'static, Message>
where
    Message: 'static + Clone + From<PreviewMessage>,
{
    // 时长未知时按「已播 + 1 秒」给滑杆一个范围，和窗口里一样。
    let duration_seconds = transport
        .duration
        .map_or(transport.position.as_secs_f32() + 1.0, |duration| {
            duration.as_secs_f32()
        })
        .max(1.0);
    let position_seconds = transport.position.as_secs_f32().min(duration_seconds);
    let seek = transport.seek;
    let progress = scrub_preview(
        slider(
            0.0..=duration_seconds,
            position_seconds,
            move |value: f32| Message::from(seek(value)),
        )
        .step(AUDIO_PROGRESS_SLIDER_STEP_SECONDS)
        .on_release(Message::from(transport.seek_committed))
        .width(Length::Fill),
        transport.scrub,
    );
    let caption = |content: String| readable_text(content).size(CAPTION_SIZE).style(muted_text);
    let times = row![
        caption(format_duration(transport.position)),
        Space::new().width(Length::Fill),
        caption(
            transport
                .duration
                .map_or_else(|| "--:--".to_owned(), format_duration)
        ),
    ];

    let end_action = tooltip(
        button(themed_icon(
            end_action_icon(transport.end_action),
            IconTone::Normal,
            SMALL_ICON_EDGE,
        ))
        .padding(6)
        .style(transparent_button_style())
        .on_press(Message::from(PreviewMessage::MediaEndActionCycled)),
        tooltip_bubble(transport.end_action_label),
        iced::widget::tooltip::Position::Top,
    );
    let play_icon = if transport.playing {
        IconSymbol::Pause
    } else {
        IconSymbol::Play
    };
    let play = button(themed_icon(play_icon, IconTone::Normal, PLAY_ICON_EDGE))
        .width(Length::Fixed(PLAY_BUTTON_EDGE))
        .height(Length::Fixed(PLAY_BUTTON_EDGE))
        .padding((PLAY_BUTTON_EDGE - PLAY_ICON_EDGE) / 2.0)
        .style(icon_button_style)
        .on_press(Message::from(transport.toggle));
    let volume = row![
        themed_icon(IconSymbol::Volume2, IconTone::Normal, SMALL_ICON_EDGE),
        slider(0.0..=1.0, transport.volume, |value: f32| {
            Message::from(PreviewMessage::MediaVolumeChanged(value))
        })
        .step(AUDIO_VOLUME_SLIDER_STEP)
        .width(Length::Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    // 左右两格等宽，播放键才在正中。
    let buttons = row![
        container(
            row![
                end_action,
                speed_menu_button(transport.speed, transport.speed_menu_open)
            ]
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(Horizontal::Left),
        play,
        container(volume).width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    column![progress, times, buttons]
        .spacing(4)
        .width(Length::Fill)
        .into()
}

fn muted_text(theme: &iced::Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(muted_text_color(theme)),
    }
}
