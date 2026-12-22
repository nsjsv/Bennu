//! 按钮：按下绕中心平滑缩一点，松开平滑回去；点得再快也看得到按下。

use std::rc::Rc;

use tondo::{accesskit, Color, FontWeight, Painter, PointerButton, PointerShape, Rect, TextLine};

use super::press::{hand, Pressable, PRESS_REACH};
use crate::glow::Spot;
use crate::theme::Theme;

use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Pressed, Status, Widget,
};

/// 文字离左右边多远（逻辑像素）。
const PADDING: f32 = 18.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonStyle {
    Primary,
    #[default]
    Tonal,
    Plain,
    Danger,
}

/// 点了以后对应用做的事。
type Action<S> = Rc<dyn Fn(&mut S)>;

pub struct Button<S: 'static> {
    label: String,
    style: ButtonStyle,
    on_press: Option<Action<S>>,
    on_middle_press: Option<Action<S>>,
    frame: Frame,
    shaped: Option<(f32, TextLine)>,
    pressable: Pressable,
}

pub fn button<S: 'static>(label: impl Into<String>) -> Button<S> {
    Button {
        label: label.into(),
        style: ButtonStyle::default(),
        on_press: None,
        on_middle_press: None,
        frame: Frame::default(),
        shaped: None,
        pressable: Pressable::new(),
    }
}

impl<S: 'static> Button<S> {
    /// 点了做什么：一个改应用状态的方法或闭包。不给就是不能点。
    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_press = Some(Rc::new(action));
        self
    }

    /// 中键按下（地址栏的一段在新标签里开）：不缩、不算点了它。
    pub fn on_middle_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_middle_press = Some(Rc::new(action));
        self
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    pub fn primary(self) -> Self {
        self.style(ButtonStyle::Primary)
    }

    pub fn danger(self) -> Self {
        self.style(ButtonStyle::Danger)
    }

    pub fn plain(self) -> Self {
        self.style(ButtonStyle::Plain)
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }
}

impl<S: 'static> Widget<S> for Button<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Button<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        if self.label != incoming.label {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.style != incoming.style || self.on_press.is_some() != incoming.on_press.is_some() {
            change |= Change::PAINT;
        }
        self.label = incoming.label;
        self.style = incoming.style;
        self.on_press = incoming.on_press;
        self.on_middle_press = incoming.on_middle_press;
        self.frame = incoming.frame;
        change
    }

    fn reach(&self) -> f32 {
        PRESS_REACH
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.body);
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let line = cx.text().line(&self.label, size, FontWeight::Medium);
            self.shaped = Some((size, line));
        }
        let (_, line) = self.shaped.as_ref().expect("刚排好");
        let scale = cx.scale();
        let content = Extent::new(
            line.width().ceil() + 2.0 * PADDING * scale,
            cx.theme().control_height * scale,
        );
        constraints.fit(self.frame, content, scale)
    }

    /// 没底色的按钮悬停时垫满窗口的悬停底，有底色的被它包着。
    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.on_press.as_ref()?;
        Some(match self.style {
            ButtonStyle::Plain => Spot::filling(bounds, theme.radius.control, scale),
            _ => Spot::wrapping(bounds, theme.radius.control * scale, scale),
        })
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let enabled = self.on_press.is_some();
        let (fill, ink, layer) = match (self.style, enabled) {
            (_, false) => (
                palette.high.with_alpha(0.55),
                palette.faint,
                Color::TRANSPARENT,
            ),
            (ButtonStyle::Primary, true) => (palette.accent, palette.on_accent, palette.on_accent),
            (ButtonStyle::Tonal, true) => (palette.high, palette.text, palette.text),
            (ButtonStyle::Plain, true) => (Color::TRANSPARENT, palette.accent, palette.accent),
            (ButtonStyle::Danger, true) => (palette.danger_soft, palette.danger, palette.danger),
        };
        let rect = cx.bounds;
        let radius = cx.px(cx.theme.radius.control);
        let scale = self.pressable.scale(rect, cx.scale);
        let scale = (scale, scale);
        painter.fill_rounded_rect_scaled(rect, radius, scale, fill);
        let hover = match cx.glow_covers_hover() {
            true => 0.0,
            false => self.pressable.hover_amount(),
        };
        let amount = 0.10 * hover + 0.10 * self.pressable.press_amount();
        if amount > 0.0 && layer.a > 0.0 {
            painter.fill_rounded_rect_scaled(rect, radius, scale, layer.with_alpha(amount));
        }
        if let Some((_, line)) = &self.shaped {
            let x = rect.x + ((rect.width as f32 - line.width()) / 2.0).round() as i32;
            let y = rect.y + ((rect.height as f32 - line.height()) / 2.0).round() as i32;
            line.draw(painter, cx.text, x, y, ink);
        }
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::Button);
        node.set_label(self.label.as_str());
        match self.on_press {
            Some(_) => node.add_action(accesskit::Action::Click),
            None => node.set_disabled(),
        }
        Some(node)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if let (
            Event::PointerPressed {
                button: PointerButton::Middle,
                ..
            },
            Some(middle),
        ) = (event, self.on_middle_press.clone())
        {
            cx.update(|app| middle(app));
            return Status::Handled;
        }
        let Some(action) = self.on_press.clone() else {
            return Status::Ignored;
        };
        match event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            } => {
                self.pressable.press();
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerReleased {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if self.pressable.release() && cx.bounds().contains(*x, *y) {
                    cx.update(|app| action(app));
                }
                Status::Handled
            }
            Event::Activate(Pressed::Itself) => {
                self.pressable.tap();
                cx.update(|app| action(app));
                Status::Handled
            }
            Event::Hovered(inside) => {
                // 样子由动画一帧帧改，框架处理完事件会推它的动画。
                self.pressable.hover(*inside);
                Status::Ignored
            }
            Event::ShowFocus(shown) => {
                self.pressable.show_focus(*shown);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pressable.animate(seconds)
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.on_press.is_some() || self.on_middle_press.is_some())
    }

    fn focusable(&self) -> bool {
        self.on_press.is_some()
    }
}

crate::into_element!(generic Button);
