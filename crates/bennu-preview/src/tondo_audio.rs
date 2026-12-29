//! Tondo 画的音频。停靠栏里从上往下：封面、歌名、参数、进度条、一行按钮。预览窗口里封面和歌名并排在上（有歌词
//! 的再往右是歌词），下面是能点能拖的波形或声谱图，两端的时间中间切换这两种图，最下面一行按钮。
//! 播到哪、在不在放在引擎里，倍速、音量、播完怎么办在媒体设置里。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    between, button, column, container, fill, fitted, gestures, icon, image, layers, paragraph,
    row, segmented, space, swap, text, Align, Corner, Edges, Element, Fit, Length, TextSize, Tone,
};

use crate::audio_preview::AudioLyrics;
use crate::audio_preview_panel::{
    audio_end_action_label, audio_is_starting_or_playing, file_summary, status_line,
};
use crate::audio_track_text::{track_subtitle, track_title};
use crate::picture::Picture;
use crate::preview::{
    AudioAnalysis, AudioAnalysisState, AudioPreviewDetails, AudioPreviewPlayback, AudioTimelineView,
};
use crate::preview_config::MediaPlaybackSettings;
use crate::preview_message::PreviewMessage;
use crate::tondo_audio_timeline::{audio_timeline, TimelineArt};
use crate::tondo_lyrics;
use crate::tondo_media::{
    clock, media_key_action, media_stack, progress_slider, transport, transport_buttons, Transport,
    INFO_GAP, TRANSPORT_GAP,
};
use crate::tondo_panel::PreviewHost;

/// 封面最大多大（逻辑像素）。
const COVER_MAX_EDGE: f32 = 280.0;
/// 没有封面时那个音符多大。
const NO_COVER_ICON_EDGE: f32 = 48.0;
/// 封面底下的影子多散。
const COVER_SHADOW: f32 = 10.0;
/// 预览窗口：四周留白，上面那排和进度图之间，封面、歌名、歌词之间。
const WINDOW_PADDING: f32 = 24.0;
const SECTION_GAP: f32 = 20.0;
const TOP_GAP: f32 = 24.0;
/// 这么宽起并排；窄的够高才从上往下排，又窄又矮的照样并排（封面小一点，歌名还看得见）。
const SIDE_BY_SIDE_MIN_WIDTH: f32 = 560.0;
const STACKED_MIN_HEIGHT: f32 = 460.0;
const TIMELINE_HEIGHT: f32 = 64.0;
/// 时间和切换那一行。
const TIMES_HEIGHT: f32 = 32.0;
const VIEW_SWITCH_WIDTH: f32 = 196.0;
/// 时间那行和按钮之间：播放键大，挨近了像贴着切换。
const BUTTONS_GAP: f32 = 12.0;
/// 并排时窗口有这么高才让歌名折行；再矮折了行，下面的艺人、参数就被挤掉了，都写成一行、放不下的省略。
const WRAPPED_INFO_MIN_HEIGHT: f32 = 380.0;
/// 窄窗口里有歌词时封面最大多大：给歌词留出几句。
const STACKED_COVER_WITH_LYRICS: f32 = 160.0;

/// 停靠栏里的一首歌。
pub(crate) fn audio_dock<H: PreviewHost>(
    host: &H,
    path: &Path,
    details: &AudioPreviewDetails,
    cover: Option<&Picture>,
) -> Element<H> {
    let engine = host.preview_engine();
    let playback = playback_of(host, path);
    let artwork: Element<H> = match cover.and_then(|handle| host.picture(handle)) {
        Some(picture) => {
            let (width, height) = (picture.width() as f32, picture.height() as f32);
            container(
                fitted(image(picture).width(fill()).height(fill()), width, height)
                    .height(Length::Shrink),
            )
            .width(fill())
            .height(Length::Shrink)
            .max_height(COVER_MAX_EDGE)
            .into()
        }
        // 没有封面（或者还在换）：只占一个图标的地方，不空出一大块。
        None => note_symbol(host),
    };
    let (position, duration) = (position_of(playback), details.probe.duration);
    let controls = transport(
        host,
        audio_transport(playback, duration, engine.media_settings),
        audio_progress(position, duration),
    );
    let info = audio_info(
        path,
        details,
        playback,
        InfoLines::Wrapped,
        TextSize::Title,
        Align::Center,
    );
    media_stack(
        artwork,
        column![info, controls].gap(TRANSPORT_GAP).width(fill()),
    )
}

/// 预览窗口里的一首歌。
pub(crate) fn audio_window<H: PreviewHost>(
    host: &H,
    path: &Path,
    details: &AudioPreviewDetails,
    cover: Option<&Picture>,
    lyrics: Option<&AudioLyrics>,
) -> Element<H> {
    let engine = host.preview_engine();
    let playback = playback_of(host, path);
    let analysis = engine
        .audio_analysis
        .as_ref()
        .filter(|analysis| analysis.path.as_path() == path);
    let position = position_of(playback);
    // 时长不知道时波形算出来的长度也能用来对齐跳转。
    let duration =
        details
            .probe
            .duration
            .or_else(|| match analysis.map(|analysis| &analysis.waveform) {
                Some(AudioAnalysisState::Ready(waveform)) => Some(waveform.duration),
                _ => None,
            });
    let progress = column![
        timeline(
            host,
            analysis,
            position,
            duration,
            details.probe.stream.sample_rate,
        ),
        between(
            clock(Some(position)),
            view_switch(analysis),
            clock(duration)
        )
        .height(TIMES_HEIGHT),
    ]
    .gap(6.0)
    .width(fill());
    let buttons = transport_buttons(
        host,
        audio_transport(playback, duration, engine.media_settings),
    );
    let controls = column![progress, buttons].gap(BUTTONS_GAP).width(fill());
    let lyrics = lyrics.map(|lyrics| {
        let browse = playback
            .map(|playback| playback.lyrics_browse)
            .unwrap_or_default();
        tondo_lyrics::lyrics(lyrics, position, browse, Align::Center)
    });
    let size = engine.preview_size;
    let side_by_side = size.width >= SIDE_BY_SIDE_MIN_WIDTH || size.height < STACKED_MIN_HEIGHT;
    let body: Element<H> = if side_by_side {
        let lines = match size.height >= WRAPPED_INFO_MIN_HEIGHT {
            true => InfoLines::Wrapped,
            false => InfoLines::Elided,
        };
        let info = audio_info(
            path,
            details,
            playback,
            lines,
            TextSize::Headline,
            Align::Start,
        );
        let mut top: Vec<Element<H>> = vec![
            container(artwork(host, cover))
                .height(fill())
                .max_height(COVER_MAX_EDGE)
                .max_width(COVER_MAX_EDGE)
                .into(),
            info,
        ];
        // 歌词在歌名右边，平分剩下的宽。
        top.extend(lyrics.map(|lyrics| container(lyrics).width(fill()).height(fill()).into()));
        column![
            row(top)
                .gap(TOP_GAP)
                .align(Align::Center)
                .width(fill())
                .height(fill()),
            controls,
        ]
        .gap(SECTION_GAP)
        .width(fill())
        .height(fill())
        .into()
    } else {
        // 有歌词时封面让一让，给歌词留几句。
        let cover_edge = match lyrics {
            Some(_) => STACKED_COVER_WITH_LYRICS,
            None => COVER_MAX_EDGE,
        };
        let mut stacked: Vec<Element<H>> = vec![
            container(artwork(host, cover))
                .width(fill())
                .height(Length::Shrink)
                .max_height(cover_edge)
                .align_x(Align::Center)
                .into(),
            audio_info(
                path,
                details,
                playback,
                InfoLines::Wrapped,
                TextSize::Headline,
                Align::Center,
            ),
            controls.into(),
        ];
        let hugging = lyrics.is_none();
        stacked.extend(lyrics);
        let stacked = column(stacked)
            .gap(SECTION_GAP)
            .align(Align::Center)
            .width(fill());
        // 没有歌词占满下面时整块在窗口正中。
        match hugging {
            true => container(stacked.height(Length::Shrink))
                .align_y(Align::Center)
                .width(fill())
                .height(fill())
                .into(),
            false => stacked.height(fill()).into(),
        }
    };
    let keys = gestures(
        container(body)
            .padding(Edges {
                top: WINDOW_PADDING / 2.0,
                ..Edges::all(WINDOW_PADDING)
            })
            .width(fill())
            .height(fill()),
    )
    .on_key(media_key_action);
    Element::from(keys).keyboard_target()
}

fn playback_of<'a, H: PreviewHost>(host: &'a H, path: &Path) -> Option<&'a AudioPreviewPlayback> {
    host.preview_engine()
        .audio_preview
        .as_ref()
        .filter(|playback| playback.path.as_path() == path)
}

fn position_of(playback: Option<&AudioPreviewPlayback>) -> Duration {
    playback.map_or(Duration::ZERO, |playback| playback.position)
}

fn audio_transport(
    playback: Option<&AudioPreviewPlayback>,
    duration: Option<Duration>,
    settings: MediaPlaybackSettings,
) -> Transport {
    Transport {
        position: position_of(playback),
        duration,
        playing: playback.is_some_and(audio_is_starting_or_playing),
        toggle: PreviewMessage::AudioPreviewPlaybackToggled,
        end_action: settings.end_action,
        end_action_label: audio_end_action_label(settings.end_action),
        speed: settings.speed,
        volume: settings.volume,
    }
}

fn note_symbol<H: PreviewHost>(host: &H) -> Element<H> {
    icon(host.symbol(IconSymbol::Music))
        .size(NO_COVER_ICON_EDGE)
        .tone(Tone::Muted)
        .into()
}

/// 窗口里的封面：按比例放，圆角，底下一层影子。没有封面（或者还在换）是一块一样大的方底，画着音符：封面到了
/// 原地淡过来，歌名不挪地方。
fn artwork<H: PreviewHost>(host: &H, cover: Option<&Picture>) -> Element<H> {
    let picture = cover.and_then(|handle| host.picture(handle));
    let there = picture.is_some();
    let (face, (width, height)): (Element<H>, _) = match picture {
        Some(picture) => {
            let size = (picture.width() as f32, picture.height() as f32);
            let shown = image(picture)
                .corner(Corner::Card)
                .width(fill())
                .height(fill());
            (container(shown).into(), size)
        }
        None => (
            container(note_symbol(host))
                .center()
                .width(fill())
                .height(fill())
                .background(Tone::Card)
                .corner(Corner::Card)
                .into(),
            (1.0, 1.0),
        ),
    };
    let framed = container(swap(face.key(there)))
        .corner(Corner::Card)
        .shadow(COVER_SHADOW)
        .width(fill())
        .height(fill());
    fitted(framed, width, height)
        .width(Length::Hug)
        .height(Length::Shrink)
        .into()
}

/// 歌名那一块的字放不下时：折行，还是省略。
#[derive(Clone, Copy)]
enum InfoLines {
    Wrapped,
    Elided,
}

/// 歌名、艺人和专辑、文件参数、出错时的说明。
fn audio_info<H: PreviewHost>(
    path: &Path,
    details: &AudioPreviewDetails,
    playback: Option<&AudioPreviewPlayback>,
    lines: InfoLines,
    title: TextSize,
    align: Align,
) -> Element<H> {
    let line = |words: String, size: TextSize, tone: Tone| -> Element<H> {
        match lines {
            InfoLines::Wrapped => paragraph(words).size(size).tone(tone).align(align).into(),
            InfoLines::Elided => text(words).size(size).tone(tone).align(align).into(),
        }
    };
    let quiet = |words: String| line(words, TextSize::Caption, Tone::Muted);
    let tags = &details.probe.tags;
    let mut info = vec![line(track_title(path, tags), title, Tone::Text)];
    info.extend(track_subtitle(tags).map(|words| line(words, TextSize::Body, Tone::Text)));
    info.push(quiet(file_summary(&details.probe.stream, details.len)));
    info.extend(playback.and_then(status_line).map(quiet));
    column(info).gap(INFO_GAP).align(align).width(fill()).into()
}

/// 切换波形和声谱图；还没有这首的分析时空着。
fn view_switch<H: PreviewHost>(analysis: Option<&AudioAnalysis>) -> Element<H> {
    let Some(analysis) = analysis else {
        return space(0.0, 0.0).into();
    };
    let views = [AudioTimelineView::Waveform, AudioTimelineView::Spectrogram];
    let chosen = views
        .iter()
        .position(|view| *view == analysis.view)
        .expect("两种图里总有一种是选着的");
    segmented([tr!("Waveform"), tr!("Spectrogram")], chosen)
        .on_select(move |host: &mut H, index| {
            host.dispatch_preview(PreviewMessage::AudioTimelineViewSelected(views[index]))
        })
        .width(VIEW_SWITCH_WIDTH)
        .into()
}

/// 进度图那一格，高度一直不变：波形或声谱图算好了就是它，没好时是普通滑杆，下面一句说这张图现在怎样（要点
/// 「生成波形」、正在算、算不出）。换的时候原地淡过去。
fn timeline<H: PreviewHost>(
    host: &H,
    analysis: Option<&AudioAnalysis>,
    position: Duration,
    duration: Option<Duration>,
    sample_rate: Option<u32>,
) -> Element<H> {
    let shown = match timeline_picture(host, analysis, position, duration, sample_rate) {
        Some((view, picture)) => picture.key(view),
        None => {
            let mut waiting = vec![audio_progress(position, duration)];
            waiting.extend(analysis.and_then(analysis_note));
            let waiting = container(column(waiting).align(Align::Center).width(fill()))
                .align_y(Align::Center)
                .width(fill())
                .height(TIMELINE_HEIGHT);
            Element::from(waiting).key("滑杆")
        }
    };
    // 图就是进度条。
    container(swap(shown))
        .width(fill())
        .named(tr!("Playback Position"))
        .into()
}

/// 图还没有时说它现在怎样；有了没有。
fn analysis_note<H: PreviewHost>(analysis: &AudioAnalysis) -> Option<Element<H>> {
    let caption = |words: String| -> Element<H> {
        text(words).size(TextSize::Caption).tone(Tone::Muted).into()
    };
    match analysis.view {
        AudioTimelineView::Waveform => match &analysis.waveform {
            AudioAnalysisState::NotRequested => Some(
                button(tr!("Generate Waveform"))
                    .plain()
                    .on_press(|host: &mut H| {
                        host.dispatch_preview(PreviewMessage::AudioWaveformRequested)
                    })
                    .into(),
            ),
            AudioAnalysisState::Computing => Some(caption(tr!("Drawing the waveform..."))),
            AudioAnalysisState::Failed(reason) => {
                Some(caption(tr!("Waveform unavailable: %1", reason)))
            }
            AudioAnalysisState::Ready(_) => None,
        },
        AudioTimelineView::Spectrogram => match &analysis.spectrogram {
            AudioAnalysisState::Computing | AudioAnalysisState::NotRequested => {
                Some(caption(tr!("Drawing the spectrogram...")))
            }
            AudioAnalysisState::Failed(reason) => {
                Some(caption(tr!("Spectrogram unavailable: %1", reason)))
            }
            AudioAnalysisState::Ready(_) => None,
        },
    }
}

/// 选着的那种图算好了就拿它当进度条，没好是 `None`。
fn timeline_picture<H: PreviewHost>(
    host: &H,
    analysis: Option<&AudioAnalysis>,
    position: Duration,
    duration: Option<Duration>,
    sample_rate: Option<u32>,
) -> Option<(&'static str, Element<H>)> {
    let analysis = analysis?;
    let duration_seconds = duration
        .map_or(position.as_secs_f32() + 1.0, |duration| {
            duration.as_secs_f32()
        })
        .max(1.0);
    let position_seconds = position.as_secs_f32().min(duration_seconds);
    let progress = |art| audio_timeline(art, position_seconds, duration_seconds, TIMELINE_HEIGHT);
    match (analysis.view, &analysis.waveform, &analysis.spectrogram) {
        (AudioTimelineView::Waveform, AudioAnalysisState::Ready(waveform), _) => Some((
            "波形",
            progress(TimelineArt::Waveform(Arc::clone(waveform))),
        )),
        (AudioTimelineView::Spectrogram, _, AudioAnalysisState::Ready(handle)) => {
            // 图还没转成 Tondo 的图片：这一帧先用滑杆。
            let picture = host.picture(handle)?;
            // 刻度在图上右边；进度压在最上面，按下、拖动归它。
            let spectrogram = layers(vec![
                image(picture)
                    .fit(Fit::Stretch)
                    .corner(Corner::Inner)
                    .width(fill())
                    .height(TIMELINE_HEIGHT)
                    .into(),
                frequency_scale(sample_rate),
                progress(TimelineArt::Spectrogram),
            ])
            .width(fill())
            .height(TIMELINE_HEIGHT);
            Some(("声谱图", spectrogram.into()))
        }
        _ => None,
    }
}

/// 声谱图是线性频率，从下往上 0 到奈奎斯特频率；标三处够看出截止线在哪。标签垫一块反色底，亮的频谱上也读得清。
fn frequency_scale<H: PreviewHost>(sample_rate: Option<u32>) -> Element<H> {
    let nyquist = sample_rate.unwrap_or(44_100) / 2;
    let label = |words: String| -> Element<H> {
        container(text(words).size(TextSize::Caption).tone(Tone::OnInverse))
            .padding(Edges::symmetric(4.0, 0.0))
            .background(Tone::Inverse)
            .corner(Corner::Tip)
            .into()
    };
    let kilohertz = |hertz: u32| format!("{} kHz", (hertz + 500) / 1000);
    container(
        column![
            label(kilohertz(nyquist)),
            space(0.0, fill()),
            label(kilohertz(nyquist / 2)),
            space(0.0, fill()),
            label("0".to_owned()),
        ]
        .align(Align::End)
        .height(fill()),
    )
    .padding(4.0)
    .align_x(Align::End)
    .width(fill())
    .height(TIMELINE_HEIGHT)
    .into()
}

fn audio_progress<H: PreviewHost>(position: Duration, duration: Option<Duration>) -> Element<H> {
    let progress = progress_slider(
        position,
        duration,
        PreviewMessage::AudioPreviewSeekRequested,
        PreviewMessage::AudioPreviewSeekCommitted,
    );
    container(progress)
        .width(fill())
        .named(tr!("Playback Position"))
        .into()
}
