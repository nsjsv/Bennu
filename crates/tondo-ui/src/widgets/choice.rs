//! 两种状态的控件：开关、勾选框、单选、标签。点一下把新状态交给应用，应用改了以后样子平滑
//! 过渡过去；应用不改，控件也不动（显示的永远是应用里的值）。

use std::rc::Rc;

use tondo::{
    accesskit, Color, FontWeight, Painter, PointerButton, PointerShape, Rect, Spring, SpringParams,
    TextLine,
};

use super::jelly::{squeezed, JellySpan, BOUNCE};
use super::press::{hand, quantize, Pressable, GLIDE, PRESS_REACH};
use super::thumb;
use crate::glow::{Spot, WRAP};
use crate::theme::{Palette, Theme};
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Pressed, Status, Widget,
};

/// 悬停底画出范围多远（逻辑像素）：开关、勾选框、单选的都是宽出 [`WRAP`]，多一个给缩放取整。
const HALO_REACH: f32 = WRAP + 1.0;
/// 单选悬停时围着圈的那个圆多大（半径，逻辑像素）。
const HALO: f32 = 17.0;
/// 勾选框 20 宽，悬停底是围着它、四边各宽出这么多的圆角方块（逻辑像素），和框同心：圆的话框的四个角离圆边只剩
/// 三个像素，看着快戳出去（2026-12-14 用户：「直角都快从高亮里戳出去了」）。
const CHECKBOX_HALO: f32 = 7.0;
/// 打勾时勾选框的底块从多小长出来：从 1 减去这么多开始，冲过头约这么多的一成。
const CHECK_POP: f32 = 0.4;
/// 点不了的淡到几成。
const LOCKED: f32 = 0.4;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Switch,
    Checkbox,
    Radio,
    /// 标签，`dot` 是前面小圆点的颜色，没有就不画点。
    Chip {
        dot: Option<Dot>,
    },
}

/// 标签前面小圆点的颜色。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dot {
    /// 这个色相（OKLCH 的角度）的标签色。
    Hue(f32),
    /// 和标签色一样亮的灰。
    Gray,
    /// 就是这个颜色，深浅都不变（设置里挑颜色的）。
    Exact(Color),
}

impl Dot {
    pub(crate) fn color(self, palette: &Palette) -> Color {
        match self {
            Dot::Hue(hue) => palette.tag(hue),
            Dot::Gray => palette.tag_gray(),
            Dot::Exact(color) => color,
        }
    }
}

impl Kind {
    fn motion(self) -> SpringParams {
        match self {
            // 开关的圆钮自己有果冻似的两头，颜色平滑过去就好。
            Kind::Switch => GLIDE,
            Kind::Checkbox | Kind::Radio => BOUNCE,
            Kind::Chip { .. } => SpringParams::FADE,
        }
    }
}

/// 现在是什么状态。
#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Off,
    /// 管着好几样东西，只有一部分开着。
    Mixed,
    On,
}

impl State {
    /// 动画停在哪：0 是关、1 是开，混着的在正中间。
    fn rest(self) -> f64 {
        match self {
            State::Off => 0.0,
            State::Mixed => 0.5,
            State::On => 1.0,
        }
    }
}

impl From<bool> for State {
    fn from(on: bool) -> Self {
        match on {
            true => State::On,
            false => State::Off,
        }
    }
}

/// 换状态时对应用做的事，参数是新状态。
type ToggleAction<S> = Rc<dyn Fn(&mut S, bool)>;

pub struct Choice<S: 'static> {
    label: String,
    state: State,
    kind: Kind,
    action: Option<ToggleAction<S>>,
    frame: Frame,
    shaped: Option<(f32, TextLine)>,
    pressable: Pressable,
    /// 0 是关、1 是开，开关圆钮的位置、勾画出来的进度都按它。
    motion: Spring,
    /// 上次画的 `motion`，取整过。
    painted_motion: i32,
    /// 开关圆钮的左右两头（按 `motion` 的单位，圆钮直径和走的距离差不多长）：滑的时候拉长，到了晃一下。
    knob: JellySpan,
    painted_knob: (i32, i32),
    /// 0 是点不了（没给动作）、1 是能点：点不了的整个淡下去，变的时候淡过去。
    unlocked: Spring,
    painted_unlocked: i32,
}

fn choice<S: 'static>(label: impl Into<String>, state: State, kind: Kind) -> Choice<S> {
    let start = state.rest();
    Choice {
        label: label.into(),
        state,
        kind,
        action: None,
        frame: Frame::default(),
        shaped: None,
        pressable: Pressable::new(),
        motion: Spring::new(start, kind.motion()),
        painted_motion: quantize(start),
        knob: JellySpan::new(start, start),
        painted_knob: (quantize(start), quantize(start)),
        unlocked: Spring::new(0.0, SpringParams::FADE),
        painted_unlocked: quantize(0.0),
    }
}

/// 开关：左边文字，右边滑动的圆钮。
pub fn switch<S: 'static>(label: impl Into<String>, on: bool) -> Choice<S> {
    choice(label, on.into(), Kind::Switch)
}

/// 勾选框：左边方框，打勾时勾从左往右画出来。
pub fn checkbox<S: 'static>(label: impl Into<String>, on: bool) -> Choice<S> {
    choice(label, on.into(), Kind::Checkbox)
}

/// 单选：一组里只有一个选中，点了只会选中、不会取消。
pub fn radio<S: 'static>(label: impl Into<String>, selected: bool) -> Choice<S> {
    choice(label, selected.into(), Kind::Radio)
}

/// 标签：圆角块，选中时换成强调色的实底。
pub fn chip<S: 'static>(label: impl Into<String>, on: bool) -> Choice<S> {
    choice(label, on.into(), Kind::Chip { dot: None })
}

/// 管着好几样东西、只有一部分开着的标签：描着强调色的边，点一下全开。
pub fn mixed_chip<S: 'static>(label: impl Into<String>) -> Choice<S> {
    choice(label, State::Mixed, Kind::Chip { dot: None })
}

impl<S: 'static> Choice<S> {
    /// 点了（指针、读屏软件）：开关、复选框翻过来，单选的选上（已经选上的不再报）。
    fn flip(&self, cx: &mut EventCx<'_, S>, action: &ToggleAction<S>) {
        let next = self.kind == Kind::Radio || self.state != State::On;
        if State::from(next) != self.state {
            cx.update(|app| action(app, next));
        }
    }

    /// 换状态时做什么，参数是新状态。不给就是不能点。
    pub fn on_toggle(mut self, action: impl Fn(&mut S, bool) + 'static) -> Self {
        self.action = Some(Rc::new(action));
        self.unlocked = Spring::new(1.0, SpringParams::FADE);
        self.painted_unlocked = quantize(1.0);
        self
    }

    /// 被选中时做什么（单选用）。
    pub fn on_select(self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_toggle(move |app, _| action(app))
    }

    /// 标签前面小圆点的颜色。
    pub fn dot(mut self, dot: Dot) -> Self {
        if let Kind::Chip { .. } = self.kind {
            self.kind = Kind::Chip { dot: Some(dot) };
        }
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    fn t(&self) -> f32 {
        self.painted_motion as f32 / 4096.0
    }

    /// 单选那个圈的中心：悬停底是围着它的一个圆。
    fn radio_center(&self, bounds: Rect, scale: f32) -> (f32, f32) {
        let size = (20.0 * scale).round();
        let top = bounds.y as f32 + (bounds.height as f32 - size) / 2.0;
        (bounds.x as f32 + size / 2.0, top + size / 2.0)
    }

    /// 勾选框、单选悬停时围着框的淡底；窗口那一块悬停底垫着时不画。
    fn paint_halo(&self, painter: &mut Painter, cx: &PaintCx<'_>) {
        let hover = self.pressable.hover_amount();
        if hover <= 0.0 || cx.glow_covers_hover() {
            return;
        }
        let color = cx.theme.palette.state_layer(0.07 * hover);
        match self.kind {
            Kind::Checkbox => {
                let halo = checkbox_halo(cx.bounds, cx.scale, cx.theme.radius.checkbox);
                painter.fill_rounded_rect(halo.rect, halo.radius, color);
            }
            _ => painter.fill_circle(
                self.radio_center(cx.bounds, cx.scale),
                cx.px(HALO).round(),
                color,
            ),
        }
    }

    fn label_y(&self, bounds: Rect, line: &TextLine) -> i32 {
        bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32
    }

    fn paint_switch(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        if let Some((_, line)) = &self.shaped {
            line.draw(
                painter,
                cx.text,
                bounds.x,
                self.label_y(bounds, line),
                palette.text,
            );
        }
        let track = switch_track(bounds, cx.scale);
        let height = track.height;
        let width = track.width;
        let on = self.t().clamp(0.0, 1.0);
        painter.fill_rounded_rect(
            track,
            height as f32 / 2.0,
            palette.high.mix(palette.accent, on),
        );
        // 浮层里没有窗口的悬停底包着：悬停时轨道自己亮一点。
        let hover = self.pressable.hover_amount();
        if hover > 0.0 && !cx.glow_covers_hover() {
            painter.fill_rounded_rect(
                track,
                height as f32 / 2.0,
                palette.state_layer(0.06 * hover),
            );
        }
        let knob = cx.px(18.0).round() / 2.0;
        let inset = (height as f32 - 2.0 * knob) / 2.0;
        let travel = width as f32 - 2.0 * (knob + inset);
        // 圆钮滑的时候两头不一起走：拉成胶囊、变扁一点，到了被挤短、鼓起来；冲到头上就挤在那里，不出界。
        let (from, to) = (
            (self.painted_knob.0 as f32 / 4096.0).max(0.0),
            (self.painted_knob.1 as f32 / 4096.0).min(1.0),
        );
        let left = track.x as f32 + inset + travel * from;
        let right = track.x as f32 + inset + 2.0 * knob + travel * to;
        let half = squeezed(2.0 * knob, right - left) / 2.0;
        let middle = track.y as f32 + height as f32 / 2.0;
        let capsule = |grow: f32| {
            [
                left - grow,
                middle - half - grow,
                right + grow,
                middle + half + grow,
            ]
        };
        let grow = self.pressable.press_amount() * cx.px(1.5).round();
        // 开关的钮开着关着都是近白的一颗：关着时落在灰底上，开着时落在强调色上。
        let thumb = capsule(grow);
        thumb::shadow(painter, thumb, half + grow, cx.scale, palette);
        // 开着时钮和强调色的底反着来：底浅（深色主题）钮就深，底深钮就浅。
        painter.fill_rounded_edges(thumb, half + grow, palette.thumb.mix(palette.on_accent, on));
    }

    fn paint_checkbox(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let size = cx.px(20.0).round() as i32;
        let edge = Rect::new(bounds.x, bounds.y + (bounds.height - size) / 2, size, size);
        let center = (
            edge.x as f32 + size as f32 / 2.0,
            edge.y as f32 + size as f32 / 2.0,
        );
        self.paint_halo(painter, cx);
        let on = self.t().clamp(0.0, 1.0);
        let radius = cx.px(cx.theme.radius.checkbox);
        // 按下整个方框缩小、松手弹开；打勾时底块从小弹出来，跟着 `t` 冲过一点再落回。
        let press = self.pressable.scale(edge, cx.scale);
        if on < 1.0 {
            painter.stroke_rounded_rect_scaled(
                edge,
                radius,
                press,
                cx.px(1.8).round(),
                palette.outline.faded(1.0 - on),
            );
        }
        if on > 0.0 {
            let grow = press * (1.0 - CHECK_POP * (1.0 - self.t()));
            painter.fill_rounded_rect_scaled(
                edge,
                radius,
                (grow, grow),
                palette.accent.with_alpha((on * 2.0).min(1.0)),
            );
            // 勾从左往右「画」出来：只画到进度对应的长度；跟着底块一起缩放，不出框。
            let unit = size as f32 / 20.0 * grow;
            let points = [(4.8, 10.4), (8.4, 14.0), (15.2, 6.6)]
                .map(|(x, y)| (center.0 + (x - 10.0) * unit, center.1 + (y - 10.0) * unit));
            painter.draw_polyline(
                &partial_polyline(&points, on),
                2.2 * unit,
                palette.on_accent,
            );
        }
        if let Some((_, line)) = &self.shaped {
            let x = edge.right() + cx.px(12.0).round() as i32;
            line.draw(
                painter,
                cx.text,
                x,
                self.label_y(bounds, line),
                palette.text,
            );
        }
    }

    fn paint_radio(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let size = cx.px(20.0).round();
        let center = (
            bounds.x as f32 + size / 2.0,
            bounds.y as f32 + bounds.height as f32 / 2.0,
        );
        self.paint_halo(painter, cx);
        let on = self.t().clamp(0.0, 1.0);
        let width = cx.px(1.8).round();
        // 按下整个圈缩小、松手弹开；圆点跟着 `t` 长出来，冲大一点再落回。
        let ring = Rect::new(
            bounds.x,
            (center.1 - size / 2.0).round() as i32,
            size as i32,
            size as i32,
        );
        let press = self.pressable.scale(ring, cx.scale);
        painter.stroke_circle(
            center,
            (size / 2.0 - width / 2.0) * press,
            width,
            palette.outline.mix(palette.accent, on),
        );
        if self.t() > 0.0 {
            painter.fill_circle(
                center,
                cx.px(5.0).round() * self.t() * press,
                palette.accent,
            );
        }
        if let Some((_, line)) = &self.shaped {
            let x = bounds.x + size as i32 + cx.px(12.0).round() as i32;
            line.draw(
                painter,
                cx.text,
                x,
                self.label_y(bounds, line),
                palette.text,
            );
        }
    }

    fn paint_chip(&self, painter: &mut Painter, cx: &mut PaintCx<'_>, dot: Option<Dot>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(cx.theme.radius.inner);
        let scale = self.pressable.scale(bounds, cx.scale);
        let scale = (scale, scale);
        // 选中的换成强调色的实底、字反过来（和勾上的勾选框、打开的开关一样）：强调色的淡底和没选的灰底只差一点
        // 亮度，分不出来（2026-12-14 用户：「标签的选中和没选的颜色根本分辨不出来」）。
        let on = self.t().clamp(0.0, 1.0);
        // 走到一半是「一部分开着」：先描出边，后一半字才反过来，停在中间时字看得清。
        let (edge, ink) = (
            palette.accent.faded((on * 2.0).min(1.0)),
            palette
                .text
                .mix(palette.on_accent, (on * 2.0 - 1.0).max(0.0)),
        );
        painter.fill_rounded_rect_scaled(
            bounds,
            radius,
            scale,
            palette.high.mix(palette.accent, on.powi(3)),
        );
        if on > 0.0 {
            painter.stroke_rounded_rect_scaled(bounds, radius, scale.0, cx.px(1.8).round(), edge);
        }
        let hover = match cx.glow_covers_hover() {
            true => 0.0,
            false => self.pressable.hover_amount(),
        };
        let layer = 0.06 * hover + 0.06 * self.pressable.press_amount();
        if layer > 0.0 {
            painter.fill_rounded_rect_scaled(bounds, radius, scale, ink.with_alpha(layer));
        }
        let mut x = bounds.x + cx.px(14.0).round() as i32;
        if let Some(dot) = dot {
            let center = (
                bounds.x as f32 + cx.px(16.0).round(),
                bounds.y as f32 + bounds.height as f32 / 2.0,
            );
            painter.fill_circle(center, cx.px(4.0).round(), dot.color(palette));
            x = bounds.x + cx.px(28.0).round() as i32;
        }
        if let Some((_, line)) = &self.shaped {
            line.draw(painter, cx.text, x, self.label_y(bounds, line), ink);
        }
    }
}

impl<S: 'static> Widget<S> for Choice<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Choice<S> = newer(newer_widget);
        let mut change =
            Change::layout_if(&(self.kind, self.frame), &(incoming.kind, incoming.frame));
        if self.label != incoming.label {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.kind != incoming.kind {
            self.motion.retune(incoming.kind.motion());
            change |= Change::PAINT;
        }
        if self.state != incoming.state {
            let target = incoming.state.rest();
            self.motion.set_target(target);
            // 只有开关有圆钮要滑；别的不动它，免得白推动画、白重画。
            if incoming.kind == Kind::Switch {
                self.knob.move_to(target, target);
            } else {
                self.knob.jump_to(target, target);
            }
            change |= Change::ANIMATE;
        }
        if self.action.is_some() != incoming.action.is_some() {
            let target = f64::from(u8::from(incoming.action.is_some()));
            self.unlocked.set_target(target);
            change |= Change::ANIMATE;
        }
        self.label = incoming.label;
        self.state = incoming.state;
        self.kind = incoming.kind;
        self.action = incoming.action;
        self.frame = incoming.frame;
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let weight = match self.kind {
            Kind::Chip { .. } => FontWeight::Medium,
            _ => FontWeight::Regular,
        };
        let size = cx.px(cx.theme().text.body);
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            self.shaped = Some((size, cx.text().line(&self.label, size, weight)));
        }
        let label = self
            .shaped
            .as_ref()
            .map_or(0.0, |(_, line)| line.width().ceil());
        let (extra, height) = match self.kind {
            Kind::Switch => (16.0 + 44.0, 40.0),
            Kind::Checkbox | Kind::Radio => (32.0, 34.0),
            Kind::Chip { dot: Some(_) } => (42.0, 32.0),
            Kind::Chip { dot: None } => (28.0, 32.0),
        };
        let content = Extent::new(label + cx.px(extra), cx.px(height));
        constraints.fit(self.frame, content, cx.scale())
    }

    /// 开关、标签被窗口的悬停底包着；勾选框、单选是围着框的一个圆。
    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.action.as_ref()?;
        match self.kind {
            Kind::Switch => {
                let track = switch_track(bounds, scale);
                return Some(Spot::wrapping(track, track.height as f32 / 2.0, scale));
            }
            Kind::Chip { .. } => {
                return Some(Spot::wrapping(bounds, theme.radius.inner * scale, scale));
            }
            Kind::Checkbox | Kind::Radio => {}
        }
        if self.kind == Kind::Checkbox {
            return Some(checkbox_halo(bounds, scale, theme.radius.checkbox));
        }
        let (x, y) = self.radio_center(bounds, scale);
        let radius = (HALO * scale).round();
        let edge = |value: f32| value.round() as i32;
        Some(Spot {
            rect: Rect::from_edges(
                edge(x - radius),
                edge(y - radius),
                edge(x + radius),
                edge(y + radius),
            ),
            radius,
            ring: None,
        })
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        // 点不了的整个淡下去：还看得出开着关着，又一眼看出改不了。
        let opacity = LOCKED + (1.0 - LOCKED) * self.painted_unlocked as f32 / 4096.0;
        painter.faded(cx.bounds, opacity, |painter| match self.kind {
            Kind::Switch => self.paint_switch(painter, cx),
            Kind::Checkbox => self.paint_checkbox(painter, cx),
            Kind::Radio => self.paint_radio(painter, cx),
            Kind::Chip { dot } => self.paint_chip(painter, cx, dot),
        });
    }

    fn reach(&self) -> f32 {
        match self.kind {
            Kind::Chip { .. } => PRESS_REACH,
            _ => HALO_REACH,
        }
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let role = match self.kind {
            Kind::Switch => accesskit::Role::Switch,
            Kind::Radio => accesskit::Role::RadioButton,
            Kind::Checkbox | Kind::Chip { .. } => accesskit::Role::CheckBox,
        };
        let mut node = accesskit::Node::new(role);
        // 名字写在旁边的没有自己的字，叫什么由外面给（[`crate::Container::named`]）。
        if !self.label.is_empty() {
            node.set_label(self.label.as_str());
        }
        node.set_toggled(match self.state {
            State::On => accesskit::Toggled::True,
            State::Mixed => accesskit::Toggled::Mixed,
            State::Off => accesskit::Toggled::False,
        });
        match self.action {
            Some(_) => node.add_action(accesskit::Action::Click),
            None => node.set_disabled(),
        }
        Some(node)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.action.clone() else {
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
                    self.flip(cx, &action);
                }
                Status::Handled
            }
            Event::Activate(Pressed::Itself) => {
                self.pressable.tap();
                self.flip(cx, &action);
                Status::Handled
            }
            Event::Hovered(inside) => {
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

    fn pointer_shape(&self) -> PointerShape {
        hand(self.action.is_some())
    }

    fn focusable(&self) -> bool {
        self.action.is_some()
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let pressed = self.pressable.animate(seconds);
        self.motion.step(seconds);
        self.knob.step(seconds);
        self.unlocked.step(seconds);
        let look = (
            quantize(self.motion.value()),
            self.knob.look(),
            quantize(self.unlocked.value()),
        );
        let painted = (
            self.painted_motion,
            self.painted_knob,
            self.painted_unlocked,
        );
        let change = pressed.change | Change::paint_if(&painted, &look);
        (
            self.painted_motion,
            self.painted_knob,
            self.painted_unlocked,
        ) = look;
        Animation {
            change,
            running: pressed.running
                || !self.motion.is_settled()
                || !self.knob.is_settled()
                || !self.unlocked.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Choice);

/// 勾选框（20 宽，贴着左边、竖着居中）外面的悬停底：四边各宽出 [`CHECKBOX_HALO`]，圆角和框同心（框是直角的
/// 时候它也是直角）。
fn checkbox_halo(bounds: Rect, scale: f32, radius: f32) -> Spot {
    let size = (20.0 * scale).round() as i32;
    let frame = Rect::new(bounds.x, bounds.y + (bounds.height - size) / 2, size, size);
    let pad = (CHECKBOX_HALO * scale).round();
    let radius = radius * scale;
    Spot {
        rect: frame.inset(-(pad as i32)),
        radius: if radius > 0.0 { radius + pad } else { 0.0 },
        ring: None,
    }
}

/// 开关的轨道：贴着右边、竖着居中。
fn switch_track(bounds: Rect, scale: f32) -> Rect {
    let (width, height) = ((44.0 * scale).round() as i32, (24.0 * scale).round() as i32);
    Rect::new(
        bounds.right() - width,
        bounds.y + (bounds.height - height) / 2,
        width,
        height,
    )
}

/// 折线从头起长度占比 `progress` 的那一段。
fn partial_polyline(points: &[(f32, f32)], progress: f32) -> Vec<(f32, f32)> {
    let lengths: Vec<f32> = points
        .windows(2)
        .map(|pair| ((pair[1].0 - pair[0].0).powi(2) + (pair[1].1 - pair[0].1).powi(2)).sqrt())
        .collect();
    let mut remaining = lengths.iter().sum::<f32>() * progress.clamp(0.0, 1.0);
    let mut partial = vec![points[0]];
    for (pair, length) in points.windows(2).zip(lengths) {
        if remaining >= length {
            partial.push(pair[1]);
            remaining -= length;
            continue;
        }
        let share = if length > 0.0 {
            remaining / length
        } else {
            0.0
        };
        partial.push((
            pair[0].0 + (pair[1].0 - pair[0].0) * share,
            pair[0].1 + (pair[1].1 - pair[0].1) * share,
        ));
        break;
    }
    partial
}
