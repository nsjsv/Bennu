//! 一段字中间的图：排字以前算好每张空出多大（[`make_room`]），排好以后照空出来的地方画（[`Inset::paint`]）。还没到的
//! 空着；在网上的、显示不了的是一小块：图标和说明，像个按钮那么高。

use std::sync::Arc;

use tondo::{Image, Level, Painter, Paragraph, PointerButton, Rect, TextLine, TextSystem};

use super::document::{InlinePicture, Side, PICTURE};
use super::editor_motion::Motion;
use super::pictures::{Need, Pictures, Sight};
use super::sheet::{Pointed, Shaper};
use crate::theme::{Palette, TextSize, Tone};
use crate::widget::{Change, Event, EventCx};
use crate::widgets::icon::{draw_icon, Icon};
use crate::widgets::text::SpanStyle;

/// 图上下各留多少（逻辑像素）：一排排的徽章之间隔开一点。
const ROW_GAP: f32 = 2.0;
/// 一小块里：两边留的、图标多大、和字隔多远。
const CHIP_PADDING: f32 = 8.0;
const CHIP_ICON: f32 = 14.0;
const CHIP_GAP: f32 = 6.0;
const CHIP_CORNER: f32 = 5.0;
/// 指针没停在上面时底多浓。
const CHIP_REST: f32 = 0.6;

/// 一段字中间的一张图。
#[derive(Clone)]
pub(super) struct Inset {
    /// 它在排出来的字里从第几个字节开始。
    pub(super) at: usize,
    pub(super) link: Arc<str>,
    look: Look,
    size: (u32, u32),
    /// 画在哪（相对段落的左上角，排好以后才知道）。
    rect: Rect,
}

#[derive(Clone)]
enum Look {
    Picture(Image),
    /// 还没到：空着。
    Coming,
    Chip(Arc<Chip>),
}

/// 画不出图时的一小块。
struct Chip {
    icon: Icon,
    label: TextLine,
    /// 点一下去网上拿。
    waits_for_reader: bool,
    padding: i32,
    side: i32,
    gap: i32,
    corner: f32,
    hairline: f32,
}

/// 给 `text` 里的每张图（`pictures`：第几个字节、是哪张）空出地方：`spans` 在它那里切开，这一栏宽 `width`。
pub(super) fn make_room<'a>(
    shaper: &mut Shaper<'_>,
    spans: &mut Vec<SpanStyle>,
    pictures: impl IntoIterator<Item = (usize, &'a InlinePicture)>,
    width: f32,
) -> Vec<Inset> {
    let gap = 2 * shaper.px(ROW_GAP).round() as u32;
    let mut insets = Vec::new();
    for (at, picture) in pictures {
        let inset = Inset::of(shaper, at, picture, width);
        let room = Level::Room(inset.size.0, inset.size.1 + gap);
        cut_out(spans, at, room);
        insets.push(inset);
    }
    insets
}

/// `spans` 在第 `at` 个字节的那一个 [`PICTURE`] 切开，它自己一截。
fn cut_out(spans: &mut Vec<SpanStyle>, at: usize, room: Level) {
    let end = at + PICTURE.len_utf8();
    let index = spans.partition_point(|span| span.end <= at);
    let around = spans[index];
    let start = index.checked_sub(1).map_or(0, |before| spans[before].end);
    let alone = SpanStyle {
        end,
        level: room,
        ..SpanStyle::default()
    };
    let before = (start < at).then_some(SpanStyle {
        end: at,
        gap: false,
        ..around
    });
    let after = (end < around.end).then_some(around);
    spans.splice(
        index..index + 1,
        before.into_iter().chain([alone]).chain(after),
    );
}

/// 排好了：每张图画在给它空出来的地方正中间。
pub(super) fn settle(insets: &mut [Inset], paragraph: &Paragraph) {
    if insets.is_empty() {
        return;
    }
    let places = paragraph.places();
    for inset in insets {
        let place = (places.iter())
            .find(|place| place.byte == inset.at)
            .expect("每张图占着一个字");
        let (width, height) = (inset.size.0 as i32, inset.size.1 as i32);
        let top = place.top + (place.height - height as f32) / 2.0;
        inset.rect = Rect::new(place.x.round() as i32, top.round() as i32, width, height);
    }
}

/// 指针挪到、按在窗口的哪里。
pub(super) fn pointer_at(event: &Event) -> Option<(f64, f64)> {
    match event {
        Event::PointerMoved { x, y } | Event::PointerPressed { x, y, .. } => Some((*x, *y)),
        _ => None,
    }
}

/// 指针的事和能点的（`under` 说窗口里的一处是什么）有没有关系：挪到了上面让它亮起来，挪开暗回去；点了等着点的图就去
/// 网上拿这一篇的图。点着了图返回真。
pub(super) fn point<S>(
    event: &Event,
    cx: &mut EventCx<'_, S>,
    motion: &mut Motion,
    pictures: &Pictures,
    under: Option<Pointed>,
) -> bool {
    let (pointed, pressed) = match event {
        Event::PointerMoved { .. } => (under, false),
        Event::PointerPressed {
            button: PointerButton::Primary,
            ..
        } => {
            let picture = matches!(under, Some(Pointed::Picture(_)));
            (under.filter(|_| !picture), picture)
        }
        Event::Hovered(false) => (None, false),
        _ => return false,
    };
    if motion.pointing.aim(pointed) {
        cx.invalidate(Change::PAINT | Change::ANIMATE);
    }
    if pressed {
        pictures.fetch_from_web();
        cx.invalidate(Change::LAYOUT | Change::PAINT | Change::ANIMATE);
    }
    pressed
}

impl Inset {
    fn of(shaper: &mut Shaper<'_>, at: usize, picture: &InlinePicture, width: f32) -> Self {
        let scale = shaper.px(1.0);
        let room = match width.is_finite() {
            true => width.max(1.0) as u32,
            // 表格先按不折行量一遍：那时还不知道多宽，照整张纸的宽要。
            false => shaper.sheet_width() as u32,
        };
        let need = |size: Option<(u32, u32)>| Need {
            room,
            shown: size.map(|(width, _)| width),
            scale,
        };
        let asked = shown_size(picture, None, scale, width);
        let sight = shaper.pictures.look(&picture.link, need(asked));
        let line = shaper.line_height(TextSize::Body);
        let (look, size) = match sight {
            Sight::Here { image, natural } => {
                let size = shown_size(picture, Some(natural), scale, width);
                let size = size.expect("知道图多大就算得出");
                if image.width() < size.0 {
                    // 要画得比解出来的宽：再要一张清楚的，到了换上。
                    shaper.pictures.look(&picture.link, need(Some(size)));
                }
                (Look::Picture(image), size)
            }
            Sight::Coming(natural) => {
                let size = shown_size(picture, natural, scale, width);
                (Look::Coming, size.unwrap_or((1, line)))
            }
            Sight::OnTheWeb => Chip::of(shaper, Icon::Download, caption(picture), true, width),
            Sight::Fetching => Chip::of(shaper, Icon::Download, caption(picture), false, width),
            Sight::Missing(reason) => {
                let words = match reason.is_empty() {
                    true => caption(picture),
                    false => format!("{} — {reason}", caption(picture)),
                };
                Chip::of(shaper, Icon::Image, words, false, width)
            }
        };
        Self {
            at,
            link: Arc::clone(&picture.link),
            look,
            size,
            rect: Rect::default(),
        }
    }

    /// 点它就去网上拿。
    pub(super) fn waits_for_reader(&self) -> bool {
        matches!(&self.look, Look::Chip(chip) if chip.waits_for_reader)
    }

    /// 占的地方（相对段落的左上角）。
    pub(super) fn rect(&self) -> Rect {
        self.rect
    }

    /// 段落的左上角在 `origin`，按 `alpha` 淡；`lit` 是指针停在它上面。
    pub(super) fn paint(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        palette: &Palette,
        origin: (i32, i32),
        alpha: f32,
        lit: bool,
    ) {
        let rect = self.rect.translate(origin.0, origin.1);
        match &self.look {
            Look::Coming => {}
            Look::Picture(image) => painter.faded(rect, alpha, |painter| {
                painter.draw_image_region(image, image.whole(), rect, rect, 0.0);
            }),
            Look::Chip(chip) => chip.paint(painter, text, palette, rect, alpha, lit),
        }
    }
}

/// 图画成多宽、多高（物理像素）：照文章里说的，只说了一边的按图的比例，都没说的按图自己的大小；比这一栏宽就整个缩到
/// 一样宽。说得不全、又还不知道图多大的算不出。
fn shown_size(
    picture: &InlinePicture,
    natural: Option<(f32, f32)>,
    scale: f32,
    width: f32,
) -> Option<(u32, u32)> {
    // 要的时候说的也是整数那么宽：差半个像素，解出来的就要缩放、不清楚。
    let width = width.floor().max(1.0);
    let side = |side: Side| match side {
        Side::Pixels(length) => Some(length * scale),
        Side::Share(share) => width.is_finite().then_some(share * width),
    };
    let across = picture.width.and_then(side);
    let down = picture.height.and_then(|height| match height {
        Side::Pixels(length) => Some(length * scale),
        // 占这一栏多高没有意义：栏有多高看里面有多少字。
        Side::Share(_) => None,
    });
    let ratio = natural.map(|(width, height)| height / width);
    let (mut across, mut down) = match (across, down, natural) {
        (Some(across), Some(down), _) => (across, down),
        (Some(across), None, Some(_)) => (across, across * ratio?),
        (None, Some(down), Some(_)) => (down / ratio?, down),
        (None, None, Some(natural)) => (natural.0 * scale, natural.1 * scale),
        (_, _, None) => return None,
    };
    if across > width {
        down *= width / across;
        across = width;
    }
    Some((across.round().max(1.0) as u32, down.round().max(1.0) as u32))
}

/// 画不出来时写什么：说明，没写说明的是文件名。
fn caption(picture: &InlinePicture) -> String {
    let alt = picture.alt.trim();
    match alt.is_empty() {
        true => {
            let link = picture.link.trim_end_matches('/');
            link.rsplit('/').next().unwrap_or(link).to_owned()
        }
        false => alt.to_owned(),
    }
}

impl Chip {
    fn of(
        shaper: &mut Shaper<'_>,
        icon: Icon,
        words: String,
        waits_for_reader: bool,
        width: f32,
    ) -> (Look, (u32, u32)) {
        let size = shaper.font_px(TextSize::Caption);
        let label = (shaper.text).line(&words, size, TextSize::Caption.weight());
        let px = |logical: f32| shaper.px(logical).round() as i32;
        let (padding, side, gap) = (px(CHIP_PADDING), px(CHIP_ICON), px(CHIP_GAP));
        let across = (2 * padding + side + gap) as f32 + label.width().ceil();
        let height = shaper.line_height(TextSize::Body) as i32;
        let look = Look::Chip(Arc::new(Chip {
            icon,
            label,
            waits_for_reader,
            padding,
            side,
            gap,
            corner: shaper.px(CHIP_CORNER),
            hairline: shaper.px(1.0).round().max(1.0),
        }));
        (look, (across.min(width.max(1.0)) as u32, height as u32))
    }

    fn paint(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        palette: &Palette,
        rect: Rect,
        alpha: f32,
        lit: bool,
    ) {
        let faded = |tone: Tone, part: f32| {
            let color = palette.tone(tone);
            color.with_alpha(color.a * alpha * part)
        };
        let fill = match lit && self.waits_for_reader {
            true => 1.0,
            false => CHIP_REST,
        };
        painter.fill_rounded_rect(rect, self.corner, faded(Tone::High, fill));
        let edge = faded(Tone::Outline, 1.0);
        painter.stroke_rounded_rect(rect, self.corner, self.hairline, edge);
        // 点了以后还没到的淡下去：在拿了。
        let (icon_tone, text_tone) = match self.waits_for_reader {
            true => (Tone::Accent, Tone::Text),
            false => (Tone::Faint, Tone::Muted),
        };
        let left = rect.x + self.padding;
        let top = rect.y + (rect.height - self.side) / 2;
        let frame = Rect::new(left, top, self.side, self.side);
        draw_icon(painter, &self.icon, frame, faded(icon_tone, 1.0));
        let left = frame.right() + self.gap;
        let top = rect.y + ((rect.height as f32 - self.label.height()) / 2.0).round() as i32;
        let room = rect.right() - self.padding - left;
        let color = faded(text_tone, 1.0);
        self.label
            .draw_fitted(painter, text, left, top, room, color);
    }
}
