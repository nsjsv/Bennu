//! 多行的一段字（预览里的正文、属性页里的值）：按宽度折行，能拖着选、双击选词、三击选一行、Ctrl+A 全选、
//! Ctrl+C 复制，右键有复制、全选。选好的进主选区（别处中键粘贴）。点了才拿焦点，不在 Tab 的路上：设置里每行
//! 的说明都是它，一段段停过去 Tab 就走不到控件了。

use std::num::NonZeroUsize;
use std::ops::Range;

use tondo::accesskit::{Node, Role};
use tondo::{Color, FontStyle, Painter, Paragraph, PointerButton, PointerShape};

use super::edit_menu::{EditCommand, EditMenu, Editing};
use super::press::{Clicks, Stretch};
use super::selection_edges::SelectionEdges;
use super::text::{
    join_spans, paint_backgrounds, paint_strikes, span_ranges, Span, SpanStyle, Whole,
};
use super::tooltip::Rested;
use crate::element::Element;
use crate::theme::{TextSize, Tone};
use crate::units::{fill, Align, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

pub struct TextBlock {
    content: String,
    /// 分截（[`rich_paragraph`]）：各截到第几个字节、什么样子；空的是整段一样。
    spans: Vec<SpanStyle>,
    size: TextSize,
    tone: Tone,
    frame: Frame,
    /// 每行怎么摆：靠左，或者在自己的宽度里居中。
    align: Align,
    /// 排好的字，和排它时的物理字号、折行宽度。
    shaped: Option<(f32, f32, Paragraph)>,
    /// 字画到自己范围外面多远（逻辑像素）。
    overhang: f32,
    /// 选中那一段的两头：拖的起点和现在的位置。
    selection: Option<(usize, usize)>,
    clicks: Clicks,
    /// 按下时选的（双击的词、三击的行）：拖着从它往外扩。
    stretch: Stretch,
    dragging: bool,
    has_focus: bool,
    /// 最近一次按下在第几个字节：刚选上时底色从这里往两边展开。
    pressed: usize,
    menu: EditMenu,
    /// 选中底色两头的动作。
    edges: SelectionEdges,
    /// 两头上一帧画在哪：变了才重画。
    painted: [i32; 2],
    /// 最多几行（[`Self::max_lines`]）。
    max_lines: Option<NonZeroUsize>,
    whole: Whole,
    /// 有人停过、全文还没收好时才有（[`Text`](super::text::Text) 也这样）。
    rested: Option<Box<Rested>>,
    /// 能不能选：点了要做别的事的字（歌词点一句从那里放）不能选，按下、拖动、右键都交给外面。
    selectable: bool,
}

/// 一段能选的多行字。默认横向占满，按宽度折行；`.width(Length::Hug)` 按内容宽（属性页里一行的值），太长
/// 照样在能占的宽度里折行。
pub fn paragraph(content: impl Into<String>) -> TextBlock {
    TextBlock {
        content: content.into(),
        spans: Vec::new(),
        size: TextSize::Body,
        tone: Tone::Text,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        align: Align::Start,
        shaped: None,
        overhang: 0.0,
        selection: None,
        clicks: Clicks::default(),
        stretch: Stretch::default(),
        dragging: false,
        has_focus: false,
        pressed: 0,
        menu: EditMenu::default(),
        edges: SelectionEdges::default(),
        painted: [i32::MIN; 2],
        max_lines: None,
        whole: Whole::Unsaid,
        rested: None,
        selectable: true,
    }
}

/// 一段分几截各自颜色、字体、删除线、垫底的字（Markdown 的行内格式、代码高亮）。字号、整段的颜色照
/// [`paragraph`] 那样设，截里没设的用整段的。选、复制按不带格式的字。
pub fn rich_paragraph(spans: impl IntoIterator<Item = Span>) -> TextBlock {
    let (content, spans) = join_spans(spans);
    TextBlock {
        spans,
        ..paragraph(content)
    }
}

impl TextBlock {
    pub fn size(mut self, size: TextSize) -> Self {
        self.size = size;
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    /// 每行居中（[`Align::Center`]）还是靠左。靠右的段落还没人要，当靠左。
    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    /// 最多这么几行，排不下时从最后一行的中间省略，两头留着（图标下面的文件名）。省掉的字选不到，所以整段不能选。
    /// 分了截的（[`rich_paragraph`]）不管。
    pub fn max_lines(mut self, lines: NonZeroUsize) -> Self {
        self.max_lines = Some(lines);
        self.selectable(false)
    }

    /// 排不下、省略了的（[`Self::max_lines`]），指针停一会儿浮出全文。
    pub fn whole_when_cut(mut self) -> Self {
        self.whole = Whole::WhenCut;
        self
    }

    fn said(&self) -> Option<&str> {
        let cut = matches!(&self.shaped, Some((_, _, paragraph)) if paragraph.is_cut());
        self.whole.said(&self.content, cut)
    }

    /// 挂在外面的：右键菜单，或者停着引出来的全文。能选的字才有菜单，限了行数的才说全文，不会一起来。
    fn float<S: 'static>(&self) -> Option<Element<S>> {
        let menu = self
            .menu
            .panel(Editing::ReadOnly, self.selected().is_some());
        menu.or_else(|| self.rested.as_ref()?.bubble(self.said()?, ""))
    }

    /// 不能选（默认能）：指针的事都交给外面那层，光标也不是 I 形。
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }

    /// 选中底色两头现在在哪、要到哪（测试看）。
    #[cfg(test)]
    pub(crate) fn selection_edges(&self) -> Option<[(f32, f32); 2]> {
        self.edges.probe()
    }

    /// 选中的那一段（空的不算）。
    fn selected(&self) -> Option<Range<usize>> {
        let (anchor, focus) = self.selection?;
        (anchor != focus).then(|| anchor.min(focus)..anchor.max(focus))
    }

    /// 选中的字（复制用）。
    pub(crate) fn selected_text(&self) -> &str {
        self.selected().map_or("", |range| &self.content[range])
    }

    fn copy<S>(&self, cx: &mut EventCx<'_, S>) {
        if self.selected().is_some() {
            cx.copy(tondo::Transfer::Text(self.selected_text().to_owned()));
        }
    }

    fn select_all<S>(&mut self, cx: &mut EventCx<'_, S>) {
        // 从光标那头（没选过是开头）往两边展开。
        let from = self.selection.map_or(0, |(_, focus)| focus);
        self.selection = Some((0, self.content.len()));
        self.aim_edges(from);
        cx.select_primary(&self.content);
        cx.invalidate(Change::ANIMATE);
    }

    /// 选中变了：两头滑到新地方；刚选上从 `from`（字节）那里往两边展开。没焦点时不显示选中。
    fn aim_edges(&mut self, from: usize) {
        let Some((_, _, paragraph)) = &self.shaped else {
            return;
        };
        let ends = self
            .selected()
            .filter(|_| self.has_focus)
            .map(|range| [range.start, range.end].map(|byte| paragraph.caret(byte).x.round()));
        self.edges.aim(ends, || paragraph.caret(from).x.round());
    }

    fn hit(&self, bounds: tondo::Rect, x: f64, y: f64) -> Option<usize> {
        let (_, _, paragraph) = self.shaped.as_ref()?;
        Some(paragraph.hit(x as f32 - bounds.x as f32, y as f32 - bounds.y as f32))
    }
}

impl<S: 'static> Widget<S> for TextBlock {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::Label);
        node.set_label(self.content.as_str());
        Some(node)
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: TextBlock = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame)
            | Change::paint_if(&self.tone, &incoming.tone)
            | Change::paint_if(&self.spans, &incoming.spans);
        let cuts = |spans: &[SpanStyle]| spans.iter().map(SpanStyle::shaping).collect::<Vec<_>>();
        if self.content != incoming.content || self.size != incoming.size {
            self.selection = None;
            self.edges.aim(None, || 0.0);
        }
        if self.content != incoming.content
            || self.size != incoming.size
            || self.align != incoming.align
            || self.max_lines != incoming.max_lines
            || cuts(&self.spans) != cuts(&incoming.spans)
        {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.content = incoming.content;
        self.spans = incoming.spans;
        self.size = incoming.size;
        self.tone = incoming.tone;
        self.frame = incoming.frame;
        self.align = incoming.align;
        self.max_lines = incoming.max_lines;
        self.whole = incoming.whole;
        if !incoming.selectable {
            self.selection = None;
            self.edges.aim(None, || 0.0);
        }
        self.selectable = incoming.selectable;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(self.float().into_iter().collect())
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        self.menu.sync_labels(cx);
        let scale = cx.scale();
        let width = constraints
            .fit(self.frame, Extent::new(constraints.max.width, 0.0), scale)
            .width;
        let size = cx.px(cx.theme().text.of(self.size));
        let stale = self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, wrap, _)| *shaped_at != size || *wrap != width);
        if stale {
            let weight = self.size.weight();
            // 限了行数的省略号在哪跟着宽度走，换了宽度要整段重来。
            let laid = self
                .shaped
                .take()
                .filter(|(shaped_at, ..)| *shaped_at == size && self.max_lines.is_none());
            let mut paragraph = match (laid, self.spans.is_empty(), self.max_lines) {
                (Some((_, _, mut laid)), _, _) => {
                    laid.rewrap(width);
                    laid
                }
                (None, true, Some(lines)) => {
                    cx.text()
                        .clamped_paragraph(&self.content, size, weight, width, lines)
                }
                (None, true, None) => cx
                    .text()
                    .paragraph(&self.content, size, weight, Some(width)),
                (None, false, _) => {
                    let parts: Vec<(&str, FontStyle)> = span_ranges(&self.spans)
                        .map(|(range, span)| (&self.content[range], span.font(weight)))
                        .collect();
                    cx.text().rich_paragraph(&parts, size, Some(width))
                }
            };
            let hugs = matches!(self.frame.width, Length::Hug | Length::Shrink);
            match (self.align, hugs) {
                (Align::Center, true) => {
                    let widest = paragraph.width().ceil();
                    paragraph.center_lines(widest);
                }
                (Align::Center, false) => paragraph.center_lines(width),
                (_, true) => paragraph.hug(),
                (_, false) => {}
            }
            self.shaped = Some((size, width, paragraph));
            // 换了排法：选中的两头直接到新地方，不从旧排法里飞过来。
            self.aim_edges(0);
            self.edges.land();
            self.painted = self.edges.places();
        }
        let (_, _, paragraph) = self.shaped.as_ref().expect("刚排好");
        let natural = match self.frame.width {
            Length::Hug | Length::Shrink => paragraph.width().ceil(),
            _ => width,
        };
        let height = paragraph.height().ceil();
        self.overhang = paragraph.overhang() / scale;
        cx.set_float(self.float());
        self.rested.take_if(|rested| rested.is_gone());
        constraints.fit(self.frame, Extent::new(natural, height), scale)
    }

    fn reach(&self) -> f32 {
        self.overhang
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, _, paragraph)) = &self.shaped else {
            return;
        };
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let placed = |range: Range<usize>| {
            paragraph
                .spans(range)
                .into_iter()
                .map(|rect| rect.translate(bounds.x, bounds.y))
                .collect()
        };
        paint_backgrounds(painter, cx, &self.spans, 1.0, placed);
        if let Some(range) = self.selected().filter(|_| self.has_focus) {
            let (x, y) = (bounds.x as f32, bounds.y as f32);
            for [left, top, right, bottom] in self.edges.rows_of(paragraph, range) {
                painter.fill_rounded_edges(
                    [x + left, y + top, x + right, y + bottom],
                    0.0,
                    palette.selection,
                );
            }
        }
        let origin = (bounds.x, bounds.y);
        if self.spans.is_empty() {
            paragraph.draw(painter, cx.text, origin, palette.tone(self.tone));
            return;
        }
        let colors: Vec<Color> = self
            .spans
            .iter()
            .map(|span| palette.tone(span.tone.unwrap_or(self.tone)))
            .collect();
        paragraph.draw_spans(painter, cx.text, origin, &colors);
        paint_strikes(painter, cx, &self.spans, &colors, placed);
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if !self.selectable {
            if matches!(event, Event::Hovered(true)) && self.said().is_some() {
                self.rested.get_or_insert_with(|| Box::new(Rested::new()));
            }
            if let Some(rested) = &mut self.rested {
                rested.event(event, cx);
            }
            return Status::Ignored;
        }
        if self.menu.open_on(event, cx) {
            cx.request_focus();
            return Status::Handled;
        }
        if self.menu.close_on(event, cx) {
            return Status::Handled;
        }
        match EditCommand::of(event) {
            Some(EditCommand::Copy) => self.copy(cx),
            Some(EditCommand::SelectAll) => self.select_all(cx),
            _ => {}
        }
        match event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                cx.request_focus();
                let Some(byte) = self.hit(cx.bounds(), *x, *y) else {
                    return Status::Handled;
                };
                let (_, _, paragraph) = self.shaped.as_ref().expect("能点到就排过");
                let clicks = self.clicks.press(cx, *x, *y);
                // 按着 Shift 单击：从原来选中的那头扩到这里。
                let anchor = self.selection.map(|(anchor, _)| anchor);
                self.stretch = match (cx.modifiers().shift, anchor, clicks) {
                    (true, Some(anchor), 1) => Stretch::press(1, anchor, paragraph),
                    _ => Stretch::press(clicks, byte, paragraph),
                };
                let range = self.stretch.origin();
                self.selection = Some(match clicks {
                    1 => self.stretch.to(byte, paragraph),
                    _ => (range.start, range.end),
                });
                self.pressed = byte;
                self.aim_edges(byte);
                self.dragging = true;
                cx.capture_pointer();
                cx.invalidate(Change::ANIMATE);
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.dragging => {
                if let (Some(byte), Some((_, _, paragraph))) =
                    (self.hit(cx.bounds(), *x, *y), &self.shaped)
                {
                    self.selection = Some(self.stretch.to(byte, paragraph));
                    self.aim_edges(self.pressed);
                    cx.invalidate(Change::ANIMATE);
                }
                Status::Handled
            }
            Event::PointerReleased { .. } if self.dragging => {
                self.dragging = false;
                cx.select_primary(self.selected_text());
                Status::Handled
            }
            Event::Key(input) if input.modifiers.ctrl && input.text.as_deref() == Some("a") => {
                self.select_all(cx);
                Status::Handled
            }
            Event::Key(input) if super::text_input::clipboard_key(input) == Some('c') => {
                self.copy(cx);
                Status::Handled
            }
            Event::Command(_) => Status::Handled,
            Event::PressedElsewhere => {
                cx.release_focus();
                Status::Handled
            }
            Event::Focused(focused) => {
                self.has_focus = *focused;
                self.aim_edges(self.pressed);
                cx.invalidate(Change::PAINT | Change::ANIMATE);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        if let Some(rested) = &mut self.rested {
            return rested.animate(seconds);
        }
        let running = self.edges.step(seconds);
        let places = self.edges.places();
        let change = Change::paint_if(&self.painted, &places);
        self.painted = places;
        Animation {
            change,
            running,
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        if self.selectable {
            PointerShape::Text
        } else {
            PointerShape::Default
        }
    }
}

crate::into_element!(TextBlock);
