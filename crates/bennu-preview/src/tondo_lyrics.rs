//! 音频预览窗口里的歌词（Tondo）。带时间轴的照 Apple Music：所有句子竖着排，当前句加粗、强调色，整列带一点弹地滑到
//! 当前句在正中；滚轮按整句翻看（引擎记着翻了几句，停手 3 秒回到当前句），点一句从这句开始放。没有时间轴的就是一个
//! 普通滚动区。iced 版（`audio_lyrics_view.rs`）只画放得下的几句、换句时整块跳；这里整列都在、滑过去。

use std::marker::PhantomData;
use std::time::Duration;

use tondo::{FontWeight, PointerShape, ScrollDelta, Spring, SpringParams};
use tondo_ui::{
    fill, gestures, newer, paragraph, rich_paragraph, scroll, span, with_pointer, Align, Animation,
    Change, Children, Constraints, Element, Event, EventCx, Extent, Frame, LayoutCx, Overflow,
    Status, TextSize, Tone, Widget,
};

use crate::audio_preview::{AudioLyrics, LyricLine};
use crate::preview::LyricsBrowse;
use crate::preview_message::PreviewMessage;
use crate::tondo_panel::PreviewHost;

/// 句与句之间空多少（逻辑像素）。
const LINE_GAP: f32 = 10.0;
/// 触控板拖多远算翻一句（逻辑像素）。
const PIXELS_PER_LINE: f64 = 28.0;
/// 换句时整列滑过去：略冲过头一点再落回（果冻那样的手感），约 0.3 秒走完。
fn glide() -> SpringParams {
    SpringParams::overshooting(220.0, 0.04, 0.25)
}

pub(crate) fn lyrics<H: PreviewHost>(
    lyrics: &AudioLyrics,
    position: Duration,
    browse: LyricsBrowse,
    align: Align,
) -> Element<H> {
    match lyrics {
        AudioLyrics::Synced(lines) => synced(
            lines,
            lyrics.current_line(position),
            browse.offset_lines,
            align,
        ),
        AudioLyrics::Plain(lines) => scroll(
            paragraph(lines.join("\n"))
                .align(align)
                .tone(Tone::Muted)
                .width(fill()),
        )
        .width(fill())
        .height(fill())
        .into(),
    }
}

fn synced<H: PreviewHost>(
    lines: &[LyricLine],
    current: Option<usize>,
    offset_lines: i32,
    align: Align,
) -> Element<H> {
    let rows: Vec<Element<H>> = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let now = current == Some(index);
            // 当前句加粗、强调色，别的句子淡一些。
            let words = if now {
                rich_paragraph([span(line.text.clone()).weight(FontWeight::Bold)])
                    .tone(Tone::Accent)
            } else {
                paragraph(line.text.clone()).tone(Tone::Muted)
            }
            .size(TextSize::Heading)
            .align(align)
            .width(fill())
            // 点一句是从那里放，不是选字。
            .selectable(false);
            let line = gestures(words).on_press(move |host: &mut H, _, _| {
                host.dispatch_preview(PreviewMessage::AudioLyricsLineSelected(index))
            });
            with_pointer(PointerShape::Pointer, line).into()
        })
        .collect();
    let focus = (!lines.is_empty()).then(|| {
        let center = current.unwrap_or(0) as i64 + i64::from(offset_lines);
        center.clamp(0, lines.len() as i64 - 1) as usize
    });
    SyncedLyrics::<H> {
        rows: Some(rows),
        focus,
        scrolled: None,
        wheel: 0.0,
        host: PhantomData,
    }
    .into()
}

struct SyncedLyrics<H: 'static> {
    rows: Option<Vec<Element<H>>>,
    /// 停在正中的那一句（当前句加上翻看的偏移）。
    focus: Option<usize>,
    /// 整列往上挪了多少（物理像素）：第一次排版时直接到位，之后滑过去。
    scrolled: Option<Spring>,
    /// 触控板拖了还不够一句的那点距离（物理像素）。
    wheel: f64,
    host: PhantomData<fn(&mut H)>,
}

impl<H: PreviewHost> Widget<H> for SyncedLyrics<H> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<H>>) -> Change {
        let incoming: SyncedLyrics<H> = newer(newer_widget);
        self.rows = incoming.rows;
        if self.focus == incoming.focus {
            return Change::NONE;
        }
        self.focus = incoming.focus;
        Change::LAYOUT
    }

    fn children(&mut self, _app: &H) -> Children<H> {
        match self.rows.take() {
            Some(rows) => Children::New(rows),
            None => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn overflow(&self) -> Overflow {
        Overflow::Clip
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, H>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        let gap = cx.px(LINE_GAP);
        let children = cx.children();
        let mut tops = Vec::with_capacity(children.len());
        let mut heights = Vec::with_capacity(children.len());
        let mut y = 0.0;
        for &child in &children {
            let size = cx.measure(
                child,
                Constraints {
                    min: Extent::new(own.width, 0.0),
                    max: Extent::new(own.width, f32::INFINITY),
                },
            );
            tops.push(y);
            heights.push(size.height);
            y += size.height + gap;
        }
        let total = (y - gap).max(0.0);
        // 焦点那句的中线放到正中；贴住开头和结尾不留空，整列比地方矮时整列居中。
        let target = match self.focus {
            _ if total <= own.height => -(own.height - total) / 2.0,
            Some(focus) if focus < tops.len() => (tops[focus] + heights[focus] / 2.0
                - own.height / 2.0)
                .clamp(0.0, total - own.height),
            _ => 0.0,
        };
        let scrolled = self
            .scrolled
            .get_or_insert_with(|| Spring::new(f64::from(target), glide()));
        if scrolled.target() != f64::from(target) {
            scrolled.set_target(f64::from(target));
        }
        let shift = scrolled.value() as f32;
        for (index, &child) in children.iter().enumerate() {
            cx.place(child, 0.0, (tops[index] - shift).round());
        }
        own
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, H>) -> Status {
        let Event::Scroll { delta, .. } = *event else {
            return Status::Ignored;
        };
        // 往下滚（正数）看后面的句子。
        let lines = match delta {
            ScrollDelta::Steps(steps) => {
                let lines = steps.abs().round().max(1.0) as i32;
                if steps < 0.0 {
                    -lines
                } else {
                    lines
                }
            }
            ScrollDelta::Pixels(pixels) => {
                self.wheel += pixels;
                let per_line = PIXELS_PER_LINE * f64::from(cx.scale());
                let lines = (self.wheel / per_line).trunc();
                self.wheel -= lines * per_line;
                lines as i32
            }
            // 手指离开触控板：不按惯性接着翻。
            ScrollDelta::Released => {
                self.wheel = 0.0;
                0
            }
        };
        if lines != 0 {
            cx.update(move |host: &mut H| {
                host.dispatch_preview(PreviewMessage::AudioLyricsBrowsed(lines))
            });
        }
        Status::Handled
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let Some(scrolled) = self.scrolled.as_mut() else {
            return Animation::IDLE;
        };
        if scrolled.is_settled() {
            return Animation::IDLE;
        }
        scrolled.step(seconds);
        Animation {
            change: Change::LAYOUT,
            running: !scrolled.is_settled(),
            ..Animation::IDLE
        }
    }
}

impl<H: PreviewHost> From<SyncedLyrics<H>> for Element<H> {
    fn from(lyrics: SyncedLyrics<H>) -> Self {
        Element::new(lyrics)
    }
}
