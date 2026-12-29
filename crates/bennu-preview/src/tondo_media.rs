//! 音频（`tondo_audio.rs`）、视频共用的零件。停靠栏里封面或画面在上，名字、参数、进度条和一行按钮在下，控件不盖在画面上。
//! 播到哪、在不在放在引擎里，倍速、音量、播完怎么办在媒体设置里。
//! 下面那块先排，剩下的高再给封面按比例放（`Length::Shrink`），窄而矮的格子里也挤不掉播放键。

use std::time::Duration;

use bennu_localization::{format_duration, tr};
use bennu_theme::icons::IconSymbol;
use tondo_ui::keyboard::{Key, KeyInput};
use tondo_ui::{
    choice_button, column, container, fill, gestures, icon, icon_button, menu_item, paragraph,
    progress, row, slider, space, text, tooltip, Align, Corner, Edges, Element, KeyAction, Length,
    Progress, Slider, TextSize, Tone,
};

use crate::media_controls::end_action_icon;
use crate::preview_config::{MediaEndAction, PlaybackSpeed};
use crate::preview_message::{MediaKeyCommand, PreviewMessage};
use crate::tondo_panel::PreviewHost;

pub(crate) const INFO_GAP: f32 = 6.0;
/// 名字、参数和进度条之间。
pub(crate) const TRANSPORT_GAP: f32 = 14.0;
/// 封面和下面那块之间。
const MEDIA_GAP: f32 = 16.0;
/// 停靠栏里封面、画面占满宽，下面的字和按钮离两边留一点：按钮的悬停底、滑块不贴着边被裁掉。
const BELOW_INSET: f32 = 12.0;
/// 音量条带图标最宽多宽：再长就和播放键抢眼了。
const VOLUME_MAX_WIDTH: f32 = 132.0;
/// 快进快退一下多少：按着 Shift 走得远。
const SHORT_SEEK: Duration = Duration::from_secs(5);
const LONG_SEEK: Duration = Duration::from_secs(30);
const VOLUME_STEP: f32 = 0.05;
/// 播放条最宽多少：地方大时不横贯整个画面。
pub(crate) const BAR_MAX_WIDTH: f32 = 720.0;
/// 播放条收起时底边那条多高。
const RESTING_PROGRESS_HEIGHT: f32 = 3.0;

const CHOICE_HEIGHT: f32 = 36.0;
const CHOICE_INSET: f32 = 8.0;
/// 信息层：离画面边、行和列之间、标签那一列多宽。
const INFO_MARGIN: f32 = 16.0;
const INFO_PADDING: f32 = 14.0;
const INFO_LABEL_WIDTH: f32 = 96.0;
const INFO_MAX_WIDTH: f32 = 520.0;

/// 盖在画面左上角的信息层：标签一列、内容一列，行多时在框里滚。
pub(crate) fn info_card<H: PreviewHost>(rows: Vec<crate::info_overlay::InfoRow>) -> Element<H> {
    let lines: Vec<Element<H>> = rows
        .into_iter()
        .map(|info| {
            row![
                container(text(info.label).tone(Tone::Muted)).width(INFO_LABEL_WIDTH),
                paragraph(info.value),
            ]
            .gap(12.0)
            .into()
        })
        .collect();
    container(
        // 按内容高，放不下才滚。
        container(tondo_ui::scroll(column(lines).gap(4.0)).height(Length::Hug))
            .padding(INFO_PADDING)
            .background(Tone::Popover)
            .corner(Corner::Popover)
            .max_width(INFO_MAX_WIDTH),
    )
    .padding(INFO_MARGIN)
    .align_x(Align::Start)
    .width(fill())
    .into()
}

/// 画面（封面）在上、下面那块在下，整块在格子里正中；点一下拿到键盘：回车播放暂停、左右快退快进、上下音量、
/// [ ] 倍速、F 全屏（音频不管 F）。
pub(crate) fn media_stack<H: PreviewHost>(
    media: impl Into<Element<H>>,
    below: impl Into<Element<H>>,
) -> Element<H> {
    let below = container(below)
        .padding(Edges::symmetric(0.0, BELOW_INSET))
        .width(fill())
        .max_width(BAR_MAX_WIDTH);
    let stack = column![media.into(), below]
        .gap(MEDIA_GAP)
        .align(Align::Center)
        .width(fill());
    let keys =
        gestures(container(stack).center().width(fill()).height(fill())).on_key(media_key_action);
    Element::from(keys).keyboard_target()
}

pub(crate) fn media_key_action<H: PreviewHost>(input: &KeyInput) -> Option<KeyAction<H>> {
    let command = media_key(input)?;
    Some(Box::new(move |host: &mut H| {
        host.dispatch_preview(PreviewMessage::MediaKey(command))
    }))
}

/// 停靠栏里的媒体键：没有信息层（I）；F 是视频全屏，音频没有全屏，交了引擎也不管。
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

/// 取值是秒的进度条：拖着交 `seek`，松手交 `committed`。时长不知道时按「已播 + 1 秒」给它一个范围。
pub(crate) fn progress_slider<H: PreviewHost>(
    position: Duration,
    duration: Option<Duration>,
    seek: fn(f32) -> PreviewMessage,
    committed: PreviewMessage,
) -> Slider<H> {
    let position = position.as_secs_f64();
    let total = duration
        .map_or(position + 1.0, |duration| duration.as_secs_f64())
        .max(1.0);
    slider(0.0..=total, position.min(total))
        .on_change(move |host: &mut H, value| host.dispatch_preview(seek(value as f32)))
        .on_release(move |host: &mut H| host.dispatch_preview(committed.clone()))
}

/// 播放条收起时贴着画面底边的一条：播到几成了。
pub(crate) fn resting_progress(position: Duration, duration: Option<Duration>) -> Progress {
    let total = duration.unwrap_or(position + Duration::from_secs(1));
    progress(position.as_secs_f64() / total.as_secs_f64()).height(RESTING_PROGRESS_HEIGHT)
}

/// 点开菜单的那几个和旁边的图标按钮一样大：只有字那么大的不好点中。
pub(crate) fn choice_face<H: PreviewHost>(content: impl Into<Element<H>>) -> Element<H> {
    container(content)
        .padding(Edges::symmetric(0.0, CHOICE_INSET))
        .height(CHOICE_HEIGHT)
        .align_y(Align::Center)
        .into()
}

pub(crate) fn speed_button<H: PreviewHost>(current: PlaybackSpeed) -> Element<H> {
    let label = text(current.label());
    choice_button(choice_face(label), move |_: &H| {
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
    })
    .into()
}

/// 进度条、两端的时间、「播完怎么办、倍速 | 播放 | 音量」一行；音频、视频只是交的消息不同。
pub(crate) struct Transport {
    pub(crate) position: Duration,
    pub(crate) duration: Option<Duration>,
    pub(crate) playing: bool,
    pub(crate) toggle: PreviewMessage,
    pub(crate) end_action: MediaEndAction,
    /// 按钮只有图标，全名放提示里。
    pub(crate) end_action_label: String,
    pub(crate) speed: PlaybackSpeed,
    pub(crate) volume: f32,
}

/// 停靠栏里的：`progress` 是最上面那条滑杆，下面两端的时间，再下面一行按钮。
pub(crate) fn transport<H: PreviewHost>(
    host: &H,
    transport: Transport,
    progress: Element<H>,
) -> Element<H> {
    let times = row![
        clock(Some(transport.position)),
        space(fill(), 0.0),
        clock(transport.duration),
    ]
    .width(fill());
    column![progress, times, transport_buttons(host, transport)]
        .gap(4.0)
        .width(fill())
        .into()
}

/// 进度两端的时间；不知道时长写「--:--」。
pub(crate) fn clock<H: PreviewHost>(time: Option<Duration>) -> Element<H> {
    text(time.map_or_else(|| "--:--".to_owned(), format_duration))
        .size(TextSize::Caption)
        .tone(Tone::Muted)
        .into()
}

/// 「播完怎么办、倍速 | 播放 | 音量」一行，播放在正中。
pub(crate) fn transport_buttons<H: PreviewHost>(host: &H, transport: Transport) -> Element<H> {
    let end_action = tooltip(
        icon_button(host.symbol(end_action_icon(transport.end_action)))
            .on_press(|host: &mut H| host.dispatch_preview(PreviewMessage::MediaEndActionCycled)),
        transport.end_action_label,
    );
    let toggle = transport.toggle;
    let (symbol, says) = match transport.playing {
        true => (IconSymbol::PauseFilled, tr!("Pause")),
        false => (IconSymbol::PlayFilled, tr!("Play")),
    };
    let play = icon_button(host.symbol(symbol))
        .prominent()
        .on_press(move |host: &mut H| host.dispatch_preview(toggle.clone()));
    let play = tooltip(play, says);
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
    row![
        container(row![end_action, speed_button(transport.speed)].align(Align::Center))
            .width(fill())
            .align_x(Align::Start),
        play,
        container(
            container(volume)
                .max_width(VOLUME_MAX_WIDTH)
                .named(tr!("Volume"))
        )
        .width(fill())
        .align_x(Align::End),
    ]
    .gap(8.0)
    .align(Align::Center)
    .width(fill())
    .into()
}
