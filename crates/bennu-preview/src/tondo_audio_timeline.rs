//! 音频预览窗口里能点、能拖的进度图（Tondo）：波形是一根根竖条，播过的是强调色；声谱图由调用方用拉满的图片垫在底下
//! （[`tondo_ui::Fit::Stretch`]），这里只压暗没播的部分、画播放头。波形刚出来时从左往右一根根从中线长起来；指针指着哪，
//! 到那里的竖条亮一点（点下去就跳到这里）。按下、拖动发 `AudioPreviewSeekRequested`，松开发
//! `AudioPreviewSeekCommitted`，和滑杆同一套消息，跳转的节流（松手才起新流）不用另写。

use std::marker::PhantomData;
use std::sync::Arc;

use tondo::{Color, Painter, PointerButton, PointerShape, Rect, Spring, SpringParams};
use tondo_ui::accesskit::{Node, Role};
use tondo_ui::{
    fill, newer, AccessCx, Animation, Change, Constraints, Element, Event, EventCx, Extent, Frame,
    LayoutCx, PaintCx, Status, Widget,
};

use crate::audio_preview::AudioWaveform;
use crate::audio_timeline::bar_levels;
use crate::preview_message::PreviewMessage;
use crate::tondo_panel::PreviewHost;

/// 竖条多宽、隔多远、最矮多矮（逻辑像素）。
const BAR_WIDTH: f32 = 3.0;
const BAR_PITCH: f32 = 5.0;
const MIN_BAR_HEIGHT: f32 = 3.0;
/// 长出来时最右边那根比最左边那根晚多少（按一根长多久算）。
const GROW_SPREAD: f32 = 1.5;
/// 指针指着的那一段往播过的颜色靠多少。
const AIMED: f32 = 0.35;
const PLAYHEAD_WIDTH: f32 = 2.0;
/// 声谱图没播的部分盖一层多深的黑。
const UNPLAYED_SPECTROGRAM_DIM: f32 = 0.45;

/// 画什么：波形自己画；声谱图垫在底下，这里只画进度。
pub(crate) enum TimelineArt {
    Waveform(Arc<AudioWaveform>),
    Spectrogram,
}

/// `height` 是逻辑像素；宽度占满。
pub(crate) fn audio_timeline<H: PreviewHost>(
    art: TimelineArt,
    position_seconds: f32,
    duration_seconds: f32,
    height: f32,
) -> Element<H> {
    let played = if duration_seconds > 0.0 {
        (position_seconds / duration_seconds).clamp(0.0, 1.0)
    } else {
        0.0
    };
    AudioTimeline::<H> {
        art,
        played,
        duration_seconds,
        frame: Frame {
            width: fill(),
            height: height.into(),
        },
        dragging: false,
        aimed: None,
        grown: None,
        host: PhantomData,
    }
    .into()
}

struct AudioTimeline<H> {
    art: TimelineArt,
    /// 播了几成，0.0–1.0。
    played: f32,
    duration_seconds: f32,
    frame: Frame,
    dragging: bool,
    /// 指针在图上哪里（窗口里的横坐标）。
    aimed: Option<f64>,
    /// 长出来几成（0 → 1）；第一次排版时起步。
    grown: Option<Spring>,
    host: PhantomData<fn(&mut H)>,
}

impl<H> AudioTimeline<H> {
    fn seconds_at(&self, x: f64, bounds: Rect) -> f32 {
        let fraction =
            ((x as f32 - bounds.x as f32) / (bounds.width as f32).max(1.0)).clamp(0.0, 1.0);
        fraction * self.duration_seconds
    }
}

/// 整张图长到 `grown` 时，横着在 `along` 处（0 左、1 右）的那根长了几成。
fn grown_at(grown: f32, along: f32) -> f32 {
    (grown * (1.0 + GROW_SPREAD) - along * GROW_SPREAD).clamp(0.0, 1.0)
}

impl<H: PreviewHost> Widget<H> for AudioTimeline<H> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<H>>) -> Change {
        let incoming: AudioTimeline<H> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        // 换了一首（窗口里按方向键）：新的波形重新长出来。
        if !same_art(&incoming.art, &self.art) {
            self.grown = None;
            change |= Change::LAYOUT;
        }
        if incoming.played != self.played
            || !same_art(&incoming.art, &self.art)
            || incoming.duration_seconds != self.duration_seconds
        {
            change |= Change::PAINT;
        }
        self.art = incoming.art;
        self.played = incoming.played;
        self.duration_seconds = incoming.duration_seconds;
        self.frame = incoming.frame;
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, H>, constraints: Constraints) -> Extent {
        if self.grown.is_none() {
            let mut grown = Spring::new(0.0, SpringParams::REARRANGE);
            grown.set_target(1.0);
            self.grown = Some(grown);
            cx.animate();
        }
        constraints.fit(self.frame, constraints.max, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let bounds = cx.bounds;
        let played_x = bounds.x as f32 + bounds.width as f32 * self.played;
        match &self.art {
            TimelineArt::Waveform(waveform) => {
                let pitch = cx.px(BAR_PITCH);
                let width = cx.px(BAR_WIDTH).round().max(1.0);
                let bars = (bounds.width as f32 / pitch).floor().max(0.0) as usize;
                let middle = bounds.y as f32 + bounds.height as f32 / 2.0;
                let grown = self
                    .grown
                    .as_ref()
                    .map_or(0.0, |grown| grown.value().clamp(0.0, 1.0) as f32);
                let aimed_x = self.aimed.map_or(played_x, |x| x as f32);
                for (index, level) in bar_levels(&waveform.levels, bars).into_iter().enumerate() {
                    let x = bounds.x as f32 + index as f32 * pitch;
                    let grown = grown_at(grown, index as f32 / bars as f32);
                    let height = (level * grown * bounds.height as f32)
                        .max(cx.px(MIN_BAR_HEIGHT))
                        .round();
                    let rest = match x < aimed_x {
                        true => palette.outline.mix(palette.accent, AIMED),
                        false => palette.outline,
                    };
                    // 播到这一根的一半就是一半的颜色，往前走时不一格一格跳。
                    let covered = ((played_x - x) / width).clamp(0.0, 1.0);
                    let color = rest.mix(palette.accent, covered);
                    let bar = Rect::new(
                        x.round() as i32,
                        (middle - height / 2.0).round() as i32,
                        width as i32,
                        height as i32,
                    );
                    painter.fill_rounded_rect(bar, width / 2.0, color);
                }
            }
            TimelineArt::Spectrogram => {
                // 没播的部分压暗，和波形的两种颜色一样一眼看出播到哪。
                let unplayed = Rect::from_edges(
                    played_x.round() as i32,
                    bounds.y,
                    bounds.right(),
                    bounds.bottom(),
                );
                painter.fill_rect(
                    unplayed,
                    Color::rgba(0.0, 0.0, 0.0, UNPLAYED_SPECTROGRAM_DIM),
                );
                let head = cx.px(PLAYHEAD_WIDTH).round().max(1.0);
                let playhead = Rect::new(
                    (played_x - head / 2.0).round() as i32,
                    bounds.y,
                    head as i32,
                    bounds.height,
                );
                painter.fill_rect(playhead, palette.accent);
            }
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, H>) -> Status {
        let seek = |seconds: f32, cx: &mut EventCx<'_, H>| {
            cx.update(move |host: &mut H| {
                host.dispatch_preview(PreviewMessage::AudioPreviewSeekRequested(seconds))
            });
        };
        match *event {
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                self.dragging = true;
                seek(self.seconds_at(x, cx.bounds()), cx);
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { x, .. } => {
                self.aimed = Some(x);
                cx.invalidate(Change::PAINT);
                if !self.dragging {
                    return Status::Ignored;
                }
                seek(self.seconds_at(x, cx.bounds()), cx);
                Status::Handled
            }
            Event::Hovered(false) => {
                self.aimed = None;
                cx.invalidate(Change::PAINT);
                Status::Ignored
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } if self.dragging => {
                self.dragging = false;
                cx.update(|host: &mut H| {
                    host.dispatch_preview(PreviewMessage::AudioPreviewSeekCommitted)
                });
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let Some(grown) = self.grown.as_mut().filter(|grown| !grown.is_settled()) else {
            return Animation::IDLE;
        };
        grown.step(seconds);
        Animation {
            change: Change::PAINT,
            running: !grown.is_settled(),
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Pointer
    }

    fn accessibility(&self, _cx: &AccessCx<'_, H>) -> Option<Node> {
        let mut node = Node::new(Role::Slider);
        node.set_numeric_value(f64::from(self.played * self.duration_seconds));
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(f64::from(self.duration_seconds));
        Some(node)
    }
}

/// 同一份波形（同一个 `Arc`）或者都是声谱图：不用重画。
fn same_art(left: &TimelineArt, right: &TimelineArt) -> bool {
    match (left, right) {
        (TimelineArt::Waveform(left), TimelineArt::Waveform(right)) => Arc::ptr_eq(left, right),
        (TimelineArt::Spectrogram, TimelineArt::Spectrogram) => true,
        _ => false,
    }
}

impl<H: PreviewHost> From<AudioTimeline<H>> for Element<H> {
    fn from(timeline: AudioTimeline<H>) -> Self {
        Element::new(timeline)
    }
}
