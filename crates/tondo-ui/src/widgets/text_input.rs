//! 单行输入框：打字、输入法、点哪光标放哪；显示的永远是应用里的值。

use std::rc::Rc;

use tondo::{
    FontWeight, LineEdit, Painter, PointerButton, PointerShape, Rect, Spring, SpringParams,
    TextLine,
};

use super::icon::{draw_icon, Icon};
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Status, Widget};

const HEIGHT: f32 = 40.0;
/// 字离左右边多远（逻辑像素）。
const PADDING: f32 = 14.0;
const RING: f32 = 2.0;
const CARET: f32 = 2.0;
const ICON: f32 = 18.0;
const ICON_GAP: f32 = 10.0;

type ChangeAction<S> = Rc<dyn Fn(&mut S, String)>;
type SubmitAction<S> = Rc<dyn Fn(&mut S)>;
type FocusAction<S> = Rc<dyn Fn(&mut S, bool)>;

pub struct TextInput<S: 'static> {
    value: String,
    placeholder: String,
    invalid: bool,
    /// 字前面的图标（搜索框的放大镜）。
    icon: Option<Icon>,
    on_change: Option<ChangeAction<S>>,
    on_submit: Option<SubmitAction<S>>,
    /// 描述里说该不该有焦点；`None` 是不管，由点击、Tab 定。
    wants_focus: Option<bool>,
    on_focus: Option<FocusAction<S>>,
    has_focus: bool,
    frame: Frame,
    edit: LineEdit,
    /// 排好的显示内容（文字中间插着正在拼的）和占位字，以及排它们时的物理字号。
    shaped: Option<Shaped>,
    hover: Spring,
    focus: Spring,
    painted: (u8, u8),
}

struct Shaped {
    size: f32,
    scale: f32,
    /// 显示的内容是空的：画占位字。
    empty: bool,
    line: TextLine,
    placeholder: TextLine,
    /// 光标在显示内容里的字节位置，拼写的范围。
    cursor: usize,
    preedit: Option<std::ops::Range<usize>>,
    /// 内容比框宽时往左挪多少，光标总在看得见的地方。
    scroll: f32,
}

/// 单行输入框。`value` 是应用里的值，改了通过 `on_change` 交回应用。
pub fn text_input<S: 'static>(value: impl Into<String>) -> TextInput<S> {
    let value = value.into();
    let mut edit = LineEdit::default();
    edit.set_text(value.clone());
    TextInput {
        value,
        placeholder: String::new(),
        invalid: false,
        icon: None,
        on_change: None,
        on_submit: None,
        wants_focus: None,
        on_focus: None,
        has_focus: false,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        edit,
        shaped: None,
        hover: Spring::new(0.0, SpringParams::FADE),
        focus: Spring::new(0.0, SpringParams::FADE),
        painted: (0, 0),
    }
}

impl<S: 'static> TextInput<S> {
    /// 空着时显示的淡字。
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// 字前面放一个图标。
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 值不对（名字里有不能用的字）：框一直用警示色圈着。
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn on_change(mut self, action: impl Fn(&mut S, String) + 'static) -> Self {
        self.on_change = Some(Rc::new(action));
        self
    }

    /// 按回车做什么。
    pub fn on_submit(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_submit = Some(Rc::new(action));
        self
    }

    /// 该不该有键盘焦点（按 `/` 跳到搜索框）。和 [`Self::on_focus`] 一起用：点进去、按 Esc
    /// 出来也交回应用，两边对得上。
    pub fn focused(mut self, focused: bool) -> Self {
        self.wants_focus = Some(focused);
        self
    }

    /// 焦点来了、走了做什么。
    pub fn on_focus(mut self, action: impl Fn(&mut S, bool) + 'static) -> Self {
        self.on_focus = Some(Rc::new(action));
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    /// 放字的那一块（物理像素）。
    fn inner(&self, bounds: Rect, scale: f32) -> Rect {
        let padding = (PADDING * scale).round() as i32;
        let left = if self.icon.is_some() {
            ((PADDING + ICON + ICON_GAP) * scale).round() as i32
        } else {
            padding
        };
        Rect::from_edges(
            bounds.x + left,
            bounds.y,
            bounds.right() - padding,
            bounds.bottom(),
        )
    }

    /// 编辑完：值变了交给应用，并且重排显示的内容。
    fn edited(&mut self, cx: &mut EventCx<'_, S>) {
        self.shaped = None;
        cx.invalidate(Change::LAYOUT | Change::PAINT);
        if self.edit.text() != self.value {
            if let Some(action) = self.on_change.clone() {
                let text = self.edit.text().to_owned();
                cx.update(|app| action(app, text));
            }
        }
    }
}

impl<S: 'static> Widget<S> for TextInput<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: TextInput<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        // 应用里的值和框里的不一样（应用在别处改了，或者没接受刚打的字）：照应用的来。
        if incoming.value != self.edit.text() {
            self.edit.set_text(incoming.value.clone());
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.placeholder != incoming.placeholder {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        change |= Change::paint_if(&self.invalid, &incoming.invalid);
        match incoming.wants_focus {
            Some(true) if !self.has_focus => change |= Change::FOCUS,
            Some(false) if self.has_focus => change |= Change::BLUR,
            _ => {}
        }
        self.wants_focus = incoming.wants_focus;
        self.on_focus = incoming.on_focus;
        self.value = incoming.value;
        self.placeholder = incoming.placeholder;
        self.invalid = incoming.invalid;
        self.on_change = incoming.on_change;
        self.on_submit = incoming.on_submit;
        self.frame = incoming.frame;
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let own = constraints.fit(self.frame, Extent::new(cx.px(200.0), cx.px(HEIGHT)), scale);
        let size = cx.theme().body * scale;
        if self
            .shaped
            .as_ref()
            .is_none_or(|shaped| shaped.size != size)
        {
            let shown = self.edit.displayed();
            let text = cx.text();
            let line = text.line(&shown.text, size, FontWeight::Regular);
            let placeholder = text.line(&self.placeholder, size, FontWeight::Regular);
            let room = self
                .inner(
                    tondo::Rect::new(0, 0, own.width as i32, own.height as i32),
                    scale,
                )
                .width as f32;
            let caret = line.x_at(shown.cursor);
            self.shaped = Some(Shaped {
                size,
                scale,
                empty: shown.text.is_empty(),
                line,
                placeholder,
                cursor: shown.cursor,
                preedit: shown.preedit,
                scroll: (caret - room + cx.px(CARET)).max(0.0).round(),
            });
        }
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some(shaped) = &self.shaped else {
            return;
        };
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(cx.theme.radius.control);
        let focus = f32::from(self.painted.1) / 255.0;
        let ring_color = if self.invalid {
            palette.danger
        } else {
            palette.accent
        };
        let ring_alpha = if self.invalid { 1.0 } else { focus };
        if ring_alpha > 0.0 {
            let ring = cx.px(RING).round();
            painter.stroke_rounded_rect(
                bounds.inset(-(ring as i32)),
                radius + ring,
                ring,
                ring_color.with_alpha(ring_alpha),
            );
        }
        let hover = f32::from(self.painted.0) / 255.0;
        painter.fill_rounded_rect(
            bounds,
            radius,
            palette.card.over(palette.state_layer(0.03 * hover)),
        );
        if let Some(icon) = self.icon {
            let side = cx.px(ICON).round() as i32;
            let frame = Rect::new(
                bounds.x + cx.px(PADDING).round() as i32,
                bounds.y + (bounds.height - side) / 2,
                side,
                side,
            );
            draw_icon(painter, icon, frame, palette.muted);
        }
        let inner = self.inner(bounds, cx.scale);
        let mut inside = painter.clipped(inner);
        let line = if shaped.empty {
            &shaped.placeholder
        } else {
            &shaped.line
        };
        let top = inner.y + ((inner.height as f32 - line.height()) / 2.0).round() as i32;
        let x = inner.x - shaped.scroll as i32;
        if shaped.empty {
            line.draw(&mut inside, cx.text, inner.x, top, palette.faint);
        } else {
            line.draw(&mut inside, cx.text, x, top, palette.text);
        }
        if let Some(range) = &shaped.preedit {
            // 正在拼的字下面一道细线，和已经上屏的分开。
            let start = x + shaped.line.x_at(range.start).round() as i32;
            let end = x + shaped.line.x_at(range.end).round() as i32;
            let baseline = top + shaped.line.height().round() as i32 - cx.px(4.0).round() as i32;
            let thickness = cx.px(1.5).round().max(1.0) as i32;
            inside.fill_rect(
                Rect::from_edges(start, baseline, end, baseline + thickness),
                palette.text,
            );
        }
        if focus > 0.5 {
            if let Some(caret) = self.caret(bounds) {
                inside.fill_rect(caret, ring_color.with_alpha(focus));
            }
        }
    }

    fn reach(&self) -> f32 {
        RING
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                // 点哪光标放哪；正在拼字时不挪，免得拼了一半的字跑到别处。
                if let (Some(shaped), None) = (&self.shaped, self.edit.preedit()) {
                    let inner = self.inner(cx.bounds(), cx.scale());
                    let offset = *x as f32 - inner.x as f32 + shaped.scroll;
                    self.edit.place_cursor(shaped.line.byte_at(offset));
                    self.shaped = None;
                    cx.invalidate(Change::LAYOUT | Change::PAINT);
                }
                cx.request_focus();
                Status::Handled
            }
            Event::Key(input) if input.key == tondo::Key::Escape => {
                cx.release_focus();
                Status::Handled
            }
            Event::Key(input) if input.key == tondo::Key::Enter => match self.on_submit.clone() {
                Some(submit) => {
                    cx.update(|app| submit(app));
                    Status::Handled
                }
                None => Status::Ignored,
            },
            Event::Key(input) => {
                if !self.edit.key(input) {
                    return Status::Ignored;
                }
                self.edited(cx);
                Status::Handled
            }
            Event::Ime(input) => {
                self.edit.ime(input.clone());
                self.edited(cx);
                Status::Handled
            }
            Event::Hovered(inside) => {
                self.hover.set_target(f64::from(u8::from(*inside)));
                Status::Ignored
            }
            Event::Focused(focused) => {
                self.has_focus = *focused;
                self.focus.set_target(f64::from(u8::from(*focused)));
                if let (Some(action), true) =
                    (self.on_focus.clone(), self.wants_focus != Some(*focused))
                {
                    let focused = *focused;
                    cx.update(|app| action(app, focused));
                }
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        self.focus.step(seconds);
        let byte = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let look = (byte(self.hover.value()), byte(self.focus.value()));
        let change = Change::paint_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: !self.hover.is_settled() || !self.focus.is_settled(),
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        PointerShape::Text
    }

    fn text_cursor(&self, bounds: Rect) -> Option<Rect> {
        self.caret(bounds)
    }
}

impl<S: 'static> TextInput<S> {
    /// 光标那一道竖线（物理像素）。
    fn caret(&self, bounds: Rect) -> Option<Rect> {
        let shaped = self.shaped.as_ref()?;
        let scale = shaped.scale;
        let inner = self.inner(bounds, scale);
        let height = shaped.line.height().round() as i32;
        let x = inner.x + (shaped.line.x_at(shaped.cursor) - shaped.scroll).round() as i32;
        let width = (CARET * scale).round().max(1.0) as i32;
        Some(Rect::new(
            x,
            inner.y + (inner.height - height) / 2,
            width,
            height,
        ))
    }
}

crate::into_element!(generic TextInput);
