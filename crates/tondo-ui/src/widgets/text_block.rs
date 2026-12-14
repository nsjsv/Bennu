//! 多行的一段字（预览里的正文、属性页里的值）：按宽度折行，能拖着选、双击选词、三击选一行、Ctrl+A 全选、
//! Ctrl+C 复制，右键有复制、全选。选好的进主选区（别处中键粘贴）。

use std::ops::Range;

use tondo::accesskit::{Node, Role};
use tondo::{FontWeight, Key, Painter, Paragraph, PointerButton, PointerShape};

use super::edit_menu::{EditCommand, EditMenu, Editing};
use super::press::Clicks;
use crate::theme::Tone;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

pub struct TextBlock {
    content: String,
    /// 字号（逻辑像素）；`None` 用主题的正文字号。
    size: Option<f32>,
    tone: Tone,
    frame: Frame,
    /// 排好的字，和排它时的物理字号、折行宽度。
    shaped: Option<(f32, f32, Paragraph)>,
    /// 选中那一段的两头：拖的起点和现在的位置。
    selection: Option<(usize, usize)>,
    clicks: Clicks,
    dragging: bool,
    has_focus: bool,
    menu: EditMenu,
}

/// 一段能选的多行字。默认横向占满，按宽度折行；`.width(Length::Hug)` 按内容宽（属性页里一行的值），太长
/// 照样在能占的宽度里折行。
pub fn paragraph(content: impl Into<String>) -> TextBlock {
    TextBlock {
        content: content.into(),
        size: None,
        tone: Tone::Text,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        shaped: None,
        selection: None,
        clicks: Clicks::default(),
        dragging: false,
        has_focus: false,
        menu: EditMenu::default(),
    }
}

impl TextBlock {
    pub fn size(mut self, logical: f32) -> Self {
        self.size = Some(logical);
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
        let size = cx.font_px(self.size.unwrap_or(cx.theme().body));
        let stale = self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, wrap, _)| *shaped_at != size || *wrap != width);
        if stale {
            let paragraph =
                cx.text()
                    .paragraph(&self.content, size, FontWeight::Regular, Some(width));
            self.shaped = Some((size, width, paragraph));
        }
        let (_, _, paragraph) = self.shaped.as_ref().expect("刚排好");
        let natural = match self.frame.width {
            Length::Hug => paragraph.width().ceil(),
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
                painter.fill_rect(span.translate(bounds.x, bounds.y), palette.accent_soft);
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
                let range = match self.clicks.press(cx, *x, *y) {
                    1 => byte..byte,
                    2 => paragraph.word_at(byte),
                    _ => paragraph.line_at(byte),
                };
                self.selection = Some((range.start, range.end));
                self.dragging = true;
                cx.capture_pointer();
                cx.invalidate(Change::PAINT);
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.dragging => {
                if let (Some(byte), Some((anchor, _))) =
                    (self.hit(cx.bounds(), *x, *y), self.selection)
                {
                    self.selection = Some((anchor, byte));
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

    fn focusable(&self) -> bool {
        true
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Text
    }
}

crate::into_element!(TextBlock);
