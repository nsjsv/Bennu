//! 快捷键的一个键：平常是一个显示键名的按钮，点了（应用开始录这个位置）就地变成录键的样子：底色平滑变成强调色、
//! 字反白（和打开的开关一样），写着「按下新的键…」；按住修饰键时实时换成「Ctrl+Shift+…」。录好了（应用交回新的
//! 键名）同一块平滑变回按钮。字换了宽度跟着走，新旧两段字交叉淡过去。
//!
//! 录着时一出现就拿键盘焦点，按的每个键都交给应用，Tab、回车、Esc 也是，不换焦点、不点按钮。点别处不放焦点：
//! 录着键去点「取消」「删掉这个键」时，按钮收到按下的那一刻还在录。
//!
//! 不呼吸、不闪：强调色实底已经够显眼，一直等着也不要帧。

use std::rc::Rc;

use tondo::{accesskit, Color, FontWeight, KeyInput, Modifiers, Painter, PointerButton};
use tondo::{PointerShape, Rect, Spring, SpringParams, TextLine};

use super::press::{hand, Pressable, GLIDE, PRESS_REACH};
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent};
use crate::widget::{
    newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Pressed, Status, Widget,
};

/// 字离左右边多远（逻辑像素），和按钮一样。
const PADDING: f32 = 18.0;

type Action<S> = Rc<dyn Fn(&mut S)>;
type KeyAction<S> = Rc<dyn Fn(&mut S, &KeyInput)>;

pub struct KeyCapture<S: 'static> {
    label: String,
    recording: bool,
    placeholder: String,
    on_press: Option<Action<S>>,
    on_key: Option<KeyAction<S>>,
    /// 录着时按住的修饰键。
    held: Modifiers,
    pressable: Pressable,
    /// 0 → 1：变成录键的样子几成。
    active: Spring,
    /// 现在显示的字（排好的）和换掉、正在淡出的那段。
    line: Option<Shaped>,
    fading: Option<Shaped>,
    /// 0 → 1：新字淡入几成（旧字反过来淡出）。
    swap: Spring,
    /// 多宽（物理像素）：字换了顺着走过去。
    width: Spring,
    /// 排的、画的都照它：变化不到一个像素、一档浓淡时不重排、不重画。
    painted: Look,
}

/// 排好的一段字：按多大的字号、什么字排的。
struct Shaped {
    size: f32,
    words: String,
    line: TextLine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    width: i32,
    active: u8,
    swap: u8,
}

/// 显示键名 `label` 的一个键；`recording` 时正在录这个位置。
pub fn key_capture<S: 'static>(label: impl Into<String>, recording: bool) -> KeyCapture<S> {
    KeyCapture {
        label: label.into(),
        recording,
        placeholder: String::new(),
        on_press: None,
        on_key: None,
        held: Modifiers::default(),
        pressable: Pressable::new(),
        active: Spring::new(f64::from(u8::from(recording)), GLIDE),
        line: None,
        fading: None,
        swap: Spring::new(1.0, SpringParams::FADE),
        width: Spring::new(0.0, SpringParams::MOTION),
        painted: Look::default(),
    }
}

impl<S: 'static> KeyCapture<S> {
    /// 录着、还没按修饰键时写什么（「按下新的键…」）。
    pub fn placeholder(mut self, words: impl Into<String>) -> Self {
        self.placeholder = words.into();
        self
    }

    /// 不在录时点了：应用开始录这个位置。
    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_press = Some(Rc::new(action));
        self
    }

    /// 录着时按了一个键（单按修饰键也算一下，是 [`tondo::Key::Modifier`]）。
    pub fn on_key(mut self, action: impl Fn(&mut S, &KeyInput) + 'static) -> Self {
        self.on_key = Some(Rc::new(action));
        self
    }

    /// 现在该显示的字。
    fn words(&self) -> String {
        if !self.recording {
            return self.label.clone();
        }
        let held = held_names(self.held);
        match held.is_empty() {
            true => self.placeholder.clone(),
            false => format!("{held}+…"),
        }
    }

    fn look(&self) -> Look {
        Look {
            width: self.width.value().round() as i32,
            active: (self.active.value().clamp(0.0, 1.0) * 255.0).round() as u8,
            swap: (self.swap.value().clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    fn fill_and_ink(&self, theme: &Theme) -> (Color, Color) {
        let palette = &theme.palette;
        let active = f32::from(self.painted.active) / 255.0;
        (
            palette.high.mix(palette.accent, active),
            palette.text.mix(palette.on_accent, active),
        )
    }
}

/// 按着的修饰键，顺序、写法和快捷键的键名一样（不翻译：桌面环境的快捷键设置里也不翻译）。
fn held_names(held: Modifiers) -> String {
    [
        (held.ctrl, "Ctrl"),
        (held.alt, "Alt"),
        (held.shift, "Shift"),
        (held.logo, "Super"),
    ]
    .iter()
    .filter(|(down, _)| *down)
    .map(|(_, name)| *name)
    .collect::<Vec<_>>()
    .join("+")
}

impl<S: 'static> Widget<S> for KeyCapture<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: KeyCapture<S> = newer(newer_widget);
        let mut change = Change::NONE;
        if incoming.recording != self.recording {
            self.active
                .set_target(f64::from(u8::from(incoming.recording)));
            self.held = Modifiers::default();
            change |= Change::ANIMATE
                | match incoming.recording {
                    true => Change::FOCUS,
                    false => Change::BLUR,
                };
        }
        if (&incoming.label, &incoming.placeholder, incoming.recording)
            != (&self.label, &self.placeholder, self.recording)
        {
            change |= Change::LAYOUT;
        }
        self.label = incoming.label;
        self.recording = incoming.recording;
        self.placeholder = incoming.placeholder;
        self.on_press = incoming.on_press;
        self.on_key = incoming.on_key;
        change
    }

    fn reach(&self) -> f32 {
        PRESS_REACH
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.body);
        let words = self.words();
        let scale = cx.scale();
        let restyled = self.line.as_ref().is_some_and(|shaped| shaped.size != size);
        if self
            .line
            .as_ref()
            .is_none_or(|shaped| shaped.words != words || restyled)
        {
            let line = cx.text().line(&words, size, FontWeight::Medium);
            let fresh = Shaped { size, words, line };
            // 第一次排、换了字号：直接是新的样子。换了字：旧的淡出、新的淡入，宽度顺着走过去。
            match self.line.replace(fresh) {
                Some(old) if !restyled => {
                    self.fading = Some(old);
                    self.swap = Spring::new(0.0, SpringParams::FADE);
                    self.swap.set_target(1.0);
                    cx.animate();
                }
                _ => self.fading = None,
            }
        }
        let line = &self.line.as_ref().expect("刚排好").line;
        let wanted = f64::from(line.width().ceil() + 2.0 * PADDING * scale);
        if self.width.value() == 0.0 || restyled {
            self.width.jump_to(wanted);
        } else if (self.width.target() - wanted).abs() > f64::EPSILON {
            self.width.set_target(wanted);
            cx.animate();
        }
        self.painted = self.look();
        constraints.fit(
            crate::units::Frame::default(),
            Extent::new(self.painted.width as f32, cx.theme().control_height * scale),
            scale,
        )
    }

    /// 自己有底色：被窗口那一块悬停底包着。
    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        (self.on_press.is_some() || self.recording)
            .then(|| Spot::wrapping(bounds, theme.radius.control * scale, scale))
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (fill, ink) = self.fill_and_ink(cx.theme);
        let rect = cx.bounds;
        let radius = cx.px(cx.theme.radius.control);
        let scale = self.pressable.scale(rect, cx.scale);
        let scale = (scale, scale);
        painter.fill_rounded_rect_scaled(rect, radius, scale, fill);
        let amount = 0.10 * self.pressable.press_amount();
        if amount > 0.0 {
            painter.fill_rounded_rect_scaled(rect, radius, scale, ink.with_alpha(amount));
        }
        let swap = f32::from(self.painted.swap) / 255.0;
        let mut draw = |shaped: &Shaped, alpha: f32| {
            if alpha <= 0.0 {
                return;
            }
            let line = &shaped.line;
            let x = rect.x + ((rect.width as f32 - line.width()) / 2.0).round() as i32;
            let y = rect.y + ((rect.height as f32 - line.height()) / 2.0).round() as i32;
            line.draw(painter, cx.text, x, y, ink.with_alpha(ink.a * alpha));
        };
        if let Some(old) = &self.fading {
            draw(old, 1.0 - swap);
        }
        if let Some(shaped) = &self.line {
            draw(shaped, swap);
        }
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::Button);
        node.set_label(self.words());
        if self.on_press.is_some() && !self.recording {
            node.add_action(accesskit::Action::Click);
        }
        Some(node)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if self.recording {
            return match event {
                Event::Key(input) => {
                    if let Some(action) = self.on_key.clone() {
                        cx.update(|app| action(app, input));
                    }
                    Status::Handled
                }
                Event::Modifiers(held) => {
                    if *held != self.held {
                        self.held = *held;
                        cx.invalidate(Change::LAYOUT);
                    }
                    Status::Handled
                }
                Event::PressedElsewhere => Status::Handled,
                _ => Status::Ignored,
            };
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
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let pressed = self.pressable.animate(seconds);
        for spring in [&mut self.active, &mut self.swap, &mut self.width] {
            spring.step(seconds);
        }
        if self.swap.is_settled() {
            self.fading = None;
        }
        let look = self.look();
        let mut change = pressed.change;
        if look.width != self.painted.width {
            change |= Change::LAYOUT;
        } else if look != self.painted {
            change |= Change::PAINT;
        }
        self.painted = look;
        Animation {
            change,
            running: pressed.running
                || !self.active.is_settled()
                || !self.swap.is_settled()
                || !self.width.is_settled(),
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.on_press.is_some() && !self.recording)
    }

    fn focusable(&self) -> bool {
        self.on_press.is_some() || self.recording
    }

    fn wants_focus(&self) -> bool {
        self.recording
    }
}

crate::into_element!(generic KeyCapture);
