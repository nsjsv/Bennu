//! 多行的一段字（预览里的正文、属性页里的值）：按宽度折行，能拖着选、双击选词、三击选一行、Ctrl+A 全选、
//! Ctrl+C 复制，右键有复制、全选。选好的进主选区（别处中键粘贴）。点了才拿焦点，不在 Tab 的路上：设置里每行
//! 的说明都是它，一段段停过去 Tab 就走不到控件了。

use std::ops::Range;

use tondo::accesskit::{Node, Role};
use tondo::{Key, Painter, Paragraph, PointerButton, PointerShape};

use super::edit_menu::{EditCommand, EditMenu, Editing};
use super::press::{Clicks, Stretch};
use crate::theme::{TextSize, Tone};
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

pub struct TextBlock {
    content: String,
    size: TextSize,
    tone: Tone,
    frame: Frame,
    /// 排好的字，和排它时的物理字号、折行宽度。
    shaped: Option<(f32, f32, Paragraph)>,
    /// 选中那一段的两头：拖的起点和现在的位置。
    selection: Option<(usize, usize)>,
    clicks: Clicks,
    /// 按下时选的（双击的词、三击的行）：拖着从它往外扩。
    stretch: Stretch,
    dragging: bool,
    has_focus: bool,
    menu: EditMenu,
}

/// 一段能选的多行字。默认横向占满，按宽度折行；`.width(Length::Hug)` 按内容宽（属性页里一行的值），太长
/// 照样在能占的宽度里折行。
pub fn paragraph(content: impl Into<String>) -> TextBlock {
    TextBlock {
        content: content.into(),
        size: TextSize::Body,
        tone: Tone::Text,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        shaped: None,
        selection: None,
        clicks: Clicks::default(),
        stretch: Stretch::default(),
        dragging: false,
        has_focus: false,
        menu: EditMenu::default(),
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
        self.selection = Some((0, self.content.len()));
        cx.select_primary(&self.content);
        cx.invalidate(Change::PAINT);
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
            | Change::paint_if(&self.tone, &incoming.tone);
        if self.content != incoming.content || self.size != incoming.size {
            self.shaped = None;
            self.selection = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.content = incoming.content;
        self.size = incoming.size;
        self.tone = incoming.tone;
        self.frame = incoming.frame;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let menu = self
            .menu
            .panel(Editing::ReadOnly, self.selected().is_some());
        Children::New(menu.into_iter().collect())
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
        let size = cx.font_px(cx.theme().text.of(self.size));
        let stale = self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, wrap, _)| *shaped_at != size || *wrap != width);
        if stale {
            let paragraph =
                cx.text()
                    .paragraph(&self.content, size, self.size.weight(), Some(width));
            self.shaped = Some((size, width, paragraph));
        }
        let (_, _, paragraph) = self.shaped.as_ref().expect("刚排好");
        let natural = match self.frame.width {
            Length::Hug | Length::Shrink => paragraph.width().ceil(),
            _ => width,
        };
        let height = paragraph.height().ceil();
        cx.set_float(
            self.menu
                .panel(Editing::ReadOnly, self.selected().is_some()),
        );
        constraints.fit(self.frame, Extent::new(natural, height), scale)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, _, paragraph)) = &self.shaped else {
            return;
        };
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        if let Some(range) = self.selected().filter(|_| self.has_focus) {
            for span in paragraph.spans(range) {
                painter.fill_rect(span.translate(bounds.x, bounds.y), palette.selection);
            }
        }
        paragraph.draw(
            painter,
            cx.text,
            (bounds.x, bounds.y),
            palette.tone(self.tone),
        );
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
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
                self.dragging = true;
                cx.capture_pointer();
                cx.invalidate(Change::PAINT);
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.dragging => {
                if let (Some(byte), Some((_, _, paragraph))) =
                    (self.hit(cx.bounds(), *x, *y), &self.shaped)
                {
                    self.selection = Some(self.stretch.to(byte, paragraph));
                    cx.invalidate(Change::PAINT);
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
            Event::Key(input) if input.key == Key::Escape => {
                cx.release_focus();
                Status::Handled
            }
            Event::PressedElsewhere => {
                cx.release_focus();
                Status::Handled
            }
            Event::Focused(focused) => {
                self.has_focus = *focused;
                cx.invalidate(Change::PAINT);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Text
    }
}

crate::into_element!(TextBlock);
