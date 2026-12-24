//! 滑块和进度条。

use std::ops::RangeInclusive;
use std::rc::Rc;

use tondo::accesskit::{Node, Role};
use tondo::{Key, Painter, PointerButton, PointerShape, Rect, Spring, SpringParams};

use super::jelly::{squeezed, JellySpan};
use super::press::{hand, quantize, Pressable};
use super::slider_hint::slider_hint;
use super::thumb;
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

/// 圆钮半径（逻辑像素）。轨道两头各让出一个半径，圆钮到头时不出界。
const KNOB_RADIUS: f32 = 9.0;
/// 悬停、按下时圆钮外面那圈光晕的半径。
const HALO_RADIUS: f32 = 16.0;
const SLIDER_HEIGHT: f32 = 24.0;
const PROGRESS_HEIGHT: f32 = 6.0;

/// 方向键一下、翻页键一下走全程的几分之一。
const KEY_STEP: f64 = 1.0 / 20.0;
const PAGE_STEP: f64 = 1.0 / 5.0;

/// 一下挪了全程的这么多才滑过去。比这小的（播放、复制时一点点往前走的）直接挪：本来就是连着的，再滑一遍要
/// 为看不出来的零点几个像素一直画，播视频时还和视频抢着上屏，画面忽快忽慢。
const GLIDE_FROM: f64 = 0.01;

type ChangeAction<S> = Rc<dyn Fn(&mut S, f64)>;
type ReleaseAction<S> = Rc<dyn Fn(&mut S)>;
type Hint<S> = Rc<dyn Fn(&S, f64) -> Element<S>>;

pub struct Slider<S: 'static> {
    range: RangeInclusive<f64>,
    value: f64,
    action: Option<ChangeAction<S>>,
    /// 松手（拖完、点完）时做什么：拖动时一路预览，松手才定下来（视频跳到那里）。
    release: Option<ReleaseAction<S>>,
    /// 指针来到上面时做什么。
    enter: Option<ReleaseAction<S>>,
    /// 指针那里浮出来的一块，参数是那里的值。
    hint: Option<Hint<S>>,
    /// 指针在上面（或者拖着）时在轨道的哪里（0..=1），离滑块左边多远（逻辑像素）。
    pointed: Option<(f64, f32)>,
    frame: Frame,
    pressable: Pressable,
    /// 圆钮左右两头在轨道上的位置，0..=1：滑过去、拖着走时拉长，停下晃一下。
    position: JellySpan,
    painted_position: (i32, i32),
    dragging: bool,
}

/// 在 `range` 里拖着选一个值。默认横向占满。
pub fn slider<S: 'static>(range: RangeInclusive<f64>, value: f64) -> Slider<S> {
    let position = fraction(&range, value);
    Slider {
        range,
        value,
        action: None,
        release: None,
        enter: None,
        hint: None,
        pointed: None,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        pressable: Pressable::new(),
        position: JellySpan::new(position, position),
        painted_position: (quantize(position), quantize(position)),
        dragging: false,
    }
}

/// `value` 在 `range` 里走到了几成。
fn fraction(range: &RangeInclusive<f64>, value: f64) -> f64 {
    let span = range.end() - range.start();
    if span > 0.0 {
        ((value - range.start()) / span).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl<S: 'static> Slider<S> {
    /// 值变了做什么（拖动时一路调）。
    pub fn on_change(mut self, action: impl Fn(&mut S, f64) + 'static) -> Self {
        self.action = Some(Rc::new(action));
        self
    }

    /// 松手时做什么（拖完、点完；键盘一下就是一次）。和 [`Self::on_change`] 一起用：拖着时一路报值，松手时定下。
    pub fn on_release(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.release = Some(Rc::new(action));
        self
    }

    /// 指针停在上面、拖着的时候，指针正上方浮出 `hint` 给的一块（视频里那一刻的画面和时间）；参数是指针那里的值。
    pub fn hint(mut self, hint: impl Fn(&S, f64) -> Element<S> + 'static) -> Self {
        self.hint = Some(Rc::new(hint));
        self
    }

    /// 指针来到上面时做什么：浮出来的那一块要现做的东西到这时才开始做。
    pub fn on_enter(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.enter = Some(Rc::new(action));
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    fn float(&self, app: &S) -> Option<Element<S>> {
        let hint = self.hint.as_ref()?;
        let (position, center) = self.pointed?;
        Some(slider_hint(hint(app, self.value_at(position)), center))
    }

    /// 指针挪到了 `x`（窗口里的物理像素）；`None` 是出去了。
    fn point(&mut self, x: Option<f64>, cx: &mut EventCx<'_, S>) {
        if self.hint.is_none() {
            return;
        }
        let (bounds, scale) = (cx.bounds(), cx.scale());
        let track = self.track(bounds, scale);
        let pointed = x.map(|x| {
            let x = x.clamp(f64::from(track.x), f64::from(track.right()));
            let center = (x - f64::from(bounds.x)) as f32 / scale;
            (self.position_at(x, bounds, scale), center)
        });
        if pointed != self.pointed {
            self.pointed = pointed;
            cx.invalidate(Change::LAYOUT);
        }
    }

    /// 轨道（物理像素）：两头各让出圆钮半径。
    fn track(&self, bounds: Rect, scale: f32) -> Rect {
        let knob = (KNOB_RADIUS * scale).round() as i32;
        let half = (2.0 * scale).round() as i32;
        let center = bounds.y + bounds.height / 2;
        Rect::from_edges(
            bounds.x + knob,
            center - half,
            bounds.right() - knob,
            center + half,
        )
    }

    /// 指针在 `x` 时对应的位置（0..=1）。
    fn position_at(&self, x: f64, bounds: Rect, scale: f32) -> f64 {
        let track = self.track(bounds, scale);
        ((x - f64::from(track.x)) / f64::from(track.width.max(1))).clamp(0.0, 1.0)
    }

    fn value_at(&self, position: f64) -> f64 {
        self.range.start() + (self.range.end() - self.range.start()) * position
    }
}

impl<S: 'static> Widget<S> for Slider<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::Slider);
        node.set_numeric_value(self.value);
        node.set_min_numeric_value(*self.range.start());
        node.set_max_numeric_value(*self.range.end());
        Some(node)
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Slider<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        // 拖动时圆钮跟着指针，应用改回来的值和指针一致，不用再滑。
        let target = fraction(&incoming.range, incoming.value);
        let step = target - self.position.target().0;
        if !self.dragging && step != 0.0 {
            if step.abs() < GLIDE_FROM {
                self.position.shift(step, step);
                let look = self.position.look();
                change |= Change::paint_if(&self.painted_position, &look);
                self.painted_position = look;
            } else {
                self.position.move_to(target, target);
                change |= Change::ANIMATE;
            }
        }
        if self.action.is_some() != incoming.action.is_some() {
            change |= Change::PAINT;
        }
        self.range = incoming.range;
        self.value = incoming.value;
        self.action = incoming.action;
        self.release = incoming.release;
        self.enter = incoming.enter;
        self.hint = incoming.hint;
        self.frame = incoming.frame;
        change
    }

    fn children(&mut self, app: &S) -> Children<S> {
        Children::New(self.float(app).into_iter().collect())
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = Extent::new(cx.px(160.0), cx.px(SLIDER_HEIGHT));
        let extent = constraints.fit(self.frame, content, cx.scale());
        // 位置按整条轨道算，圆钮只占一小段：晃多少要按圆钮自己的长度。
        let knob = 2.0 * (KNOB_RADIUS * cx.scale()).round();
        self.position
            .set_own_length(f64::from(knob / (extent.width - knob).max(1.0)));
        let float = self.float(cx.app());
        cx.set_float(float);
        extent
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let track = self.track(cx.bounds, cx.scale);
        let radius = track.height as f32 / 2.0;
        painter.fill_rounded_rect(track, radius, palette.high);
        // 圆钮两头不一起走：拉成胶囊、变扁一点，到了被挤短、鼓起来；冲到轨道头上就挤在那里，不出界。
        let at = |painted: i32| {
            track.x as f32 + track.width as f32 * (painted as f32 / 4096.0).clamp(0.0, 1.0)
        };
        let (from, to) = (at(self.painted_position.0), at(self.painted_position.1));
        let knob_x = (from + to) / 2.0;
        let filled = Rect::from_edges(track.x, track.y, knob_x.round() as i32, track.bottom());
        painter.fill_rounded_rect(filled, radius, palette.accent);
        let middle = track.y as f32 + track.height as f32 / 2.0;
        let knob = cx.px(KNOB_RADIUS).round();
        let half = squeezed(2.0 * knob, to - from + 2.0 * knob) / 2.0;
        let capsule = |reach: f32| {
            let grow = reach - knob;
            [
                from - knob - grow,
                middle - half - grow,
                to + knob + grow,
                middle + half + grow,
            ]
        };
        // 悬停时被窗口的悬停底包着，光晕只在按住拖的时候亮；浮层里没有窗口的悬停底，悬停也亮。
        let press = self.pressable.press_amount();
        let halo = match cx.glow_covers_hover() {
            true => press,
            false => self.pressable.hover_amount().max(press),
        };
        if halo > 0.0 {
            let reach = cx.px(HALO_RADIUS).round();
            painter.fill_rounded_edges(
                capsule(reach),
                half + reach - knob,
                palette.accent.with_alpha(0.16 * halo),
            );
        }
        // 圆钮是近白的一颗、底下垫影子，像能捏住的东西；强调色只留给走过的那段轨道和光晕。
        let thumb = capsule(knob);
        thumb::shadow(painter, thumb, half, cx.scale, palette);
        painter.fill_rounded_edges(thumb, half, palette.thumb);
    }

    /// 圆钮到两头时光晕超出左右边的量；上下超出的比这少（控件比圆钮高）。
    fn reach(&self) -> f32 {
        HALO_RADIUS - KNOB_RADIUS
    }

    /// 整条被窗口的悬停底包着：圆钮、轨道两头都是圆的，包着它的一圈也是胶囊。
    fn hover_spot(&self, bounds: Rect, scale: f32, _theme: &Theme) -> Option<Spot> {
        self.action.as_ref()?;
        Some(Spot::wrapping(bounds, bounds.height as f32 / 2.0, scale))
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.action.clone() else {
            return Status::Ignored;
        };
        let report = |slider: &mut Self, cx: &mut EventCx<'_, S>, position: f64| {
            let value = slider.value_at(position);
            if value != slider.value {
                cx.update(|app| action(app, value));
            }
        };
        match *event {
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                // 点在别处：圆钮滑过去；之后拖动紧跟指针。
                let position = self.position_at(x, cx.bounds(), cx.scale());
                self.dragging = true;
                self.pressable.press();
                self.position.move_to(position, position);
                report(self, cx, position);
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { x, .. } if self.dragging => {
                self.point(Some(x), cx);
                let position = self.position_at(x, cx.bounds(), cx.scale());
                self.position.follow(position, position);
                report(self, cx, position);
                Status::Handled
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } if self.dragging => {
                self.dragging = false;
                self.pressable.release();
                if let Some(release) = self.release.clone() {
                    cx.update(move |app| release(app));
                }
                Status::Handled
            }
            Event::PointerMoved { x, .. } => {
                self.point(Some(x), cx);
                Status::Ignored
            }
            Event::Hovered(inside) => {
                self.pressable.hover(inside);
                match (inside, self.enter.clone()) {
                    (true, Some(enter)) => cx.update(move |app| enter(app)),
                    (true, None) => {}
                    (false, _) => self.point(None, cx),
                }
                Status::Ignored
            }
            Event::ShowFocus(shown) => {
                self.pressable.show_focus(shown);
                Status::Ignored
            }
            _ => match event {
                // 键盘：左下减、右上加，翻页键走一大步，Home、End 到头；圆钮滑过去。
                Event::Key(input) => {
                    let current = fraction(&self.range, self.value);
                    let position = match input.key {
                        Key::Left | Key::Down => current - KEY_STEP,
                        Key::Right | Key::Up => current + KEY_STEP,
                        Key::PageDown => current - PAGE_STEP,
                        Key::PageUp => current + PAGE_STEP,
                        Key::Home => 0.0,
                        Key::End => 1.0,
                        _ => return Status::Ignored,
                    }
                    .clamp(0.0, 1.0);
                    self.position.move_to(position, position);
                    report(self, cx, position);
                    if let Some(release) = self.release.clone() {
                        cx.update(move |app| release(app));
                    }
                    Status::Handled
                }
                _ => Status::Ignored,
            },
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.action.is_some())
    }

    fn focusable(&self) -> bool {
        self.action.is_some()
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let pressed = self.pressable.animate(seconds);
        self.position.step(seconds);
        let position = self.position.look();
        let change = pressed.change | Change::paint_if(&self.painted_position, &position);
        self.painted_position = position;
        Animation {
            change,
            running: pressed.running || !self.position.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Slider);

/// 进度条：值跳了一段平滑走过去。
pub struct Progress {
    fraction: f64,
    frame: Frame,
    shown: Spring,
    painted: i32,
}

/// `fraction` 是 0..=1 的进度。默认横向占满。
pub fn progress(fraction: f64) -> Progress {
    let fraction = fraction.clamp(0.0, 1.0);
    Progress {
        fraction,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        shown: Spring::new(fraction, SpringParams::FADE),
        painted: quantize(fraction),
    }
}

impl Progress {
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    /// 细线那样的一条；没说时和别处的进度条一样高。
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.frame.height = height.into();
        self
    }
}

impl<S: 'static> Widget<S> for Progress {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        Some(progress_node(Some(self.fraction)))
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Progress = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        let step = incoming.fraction - self.shown.target();
        if step.abs() < GLIDE_FROM {
            self.shown.shift(step);
            let shown = quantize(self.shown.value());
            change |= Change::paint_if(&self.painted, &shown);
            self.painted = shown;
        } else {
            self.shown.set_target(incoming.fraction);
            change |= Change::ANIMATE;
        }
        self.fraction = incoming.fraction;
        self.frame = incoming.frame;
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = Extent::new(cx.px(160.0), cx.px(PROGRESS_HEIGHT));
        constraints.fit(self.frame, content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let track = cx.bounds;
        let radius = track.height as f32 / 2.0;
        painter.fill_rounded_rect(track, radius, palette.high);
        let width =
            (track.width as f32 * (self.painted as f32 / 4096.0).clamp(0.0, 1.0)).round() as i32;
        if width > 0 {
            // 刚开始那一点也画成完整的胶囊，不画成被切掉一半的圆。
            let filled = Rect::new(track.x, track.y, width.max(track.height), track.height);
            painter.fill_rounded_rect(filled, radius, palette.accent);
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        let shown = quantize(self.shown.value());
        let change = Change::paint_if(&self.painted, &shown);
        self.painted = shown;
        Animation {
            change,
            running: !self.shown.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(Progress);

/// 进度条、环形进度给读屏软件的：百分之几；不知道进度（转圈）的不带数。
pub(crate) fn progress_node(fraction: Option<f64>) -> Node {
    let mut node = Node::new(Role::ProgressIndicator);
    if let Some(fraction) = fraction {
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(100.0);
        node.set_numeric_value((fraction * 100.0).round());
    }
    node
}
