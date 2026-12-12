//! 分段：几段里选一段。选中块能按住拖，跟着指针走，在哪段松手选哪段。

use std::rc::Rc;

use tondo::{FontWeight, Painter, PointerButton, Rect, Spring, TextLine};

use super::press::{quantize, Pressable, FOLLOW, GLIDE};
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Status, Widget};

/// 每段字左右各留多少（逻辑像素）。
const SEGMENT_PADDING: f32 = 16.0;
/// 选中块离底边多远（逻辑像素）。
const KNOB_INSET: f32 = 3.0;
/// 选中块的影子画出范围多远（逻辑像素）。
const SHADOW_REACH: f32 = 6.0;

type SelectAction<S> = Rc<dyn Fn(&mut S, usize)>;

pub struct Segmented<S: 'static> {
    options: Vec<String>,
    selected: usize,
    action: Option<SelectAction<S>>,
    frame: Frame,
    shaped: Option<(f32, Vec<TextLine>)>,
    pressable: Pressable,
    /// 选中块在第几段（小数：拖动、滑动中途）。
    knob: Spring,
    painted_knob: i32,
    /// 正在拖：按下的地方离选中块中心几段。
    grab: Option<f64>,
}

/// 几段里选一段：`segmented(["列表", "图标", "分栏"], 0)`。
pub fn segmented<S: 'static, L: Into<String>>(
    options: impl IntoIterator<Item = L>,
    selected: usize,
) -> Segmented<S> {
    let options: Vec<String> = options.into_iter().map(Into::into).collect();
    Segmented {
        options,
        selected,
        action: None,
        frame: Frame::default(),
        shaped: None,
        pressable: Pressable::new(),
        knob: Spring::new(selected as f64, GLIDE),
        painted_knob: quantize(selected as f64),
        grab: None,
    }
}

impl<S: 'static> Segmented<S> {
    /// 选了某一段时做什么，参数是第几段。
    pub fn on_select(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.action = Some(Rc::new(action));
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    fn last(&self) -> f64 {
        self.options.len().saturating_sub(1) as f64
    }

    /// 指针在 `x` 时选中块中心对着第几段（小数）。
    fn position(&self, x: f64, bounds: Rect) -> f64 {
        let count = self.options.len().max(1) as f64;
        let segment = f64::from(bounds.width) / count;
        ((x - f64::from(bounds.x)) / segment - 0.5).clamp(-0.5, count - 0.5)
    }
}

impl<S: 'static> Widget<S> for Segmented<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Segmented<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        if self.options != incoming.options {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        // 显示的永远是应用里的值：松手后应用没改，选中块滑回原来那段。
        if self.grab.is_none() && self.knob.target() != incoming.selected as f64 {
            self.knob.set_target(incoming.selected as f64);
            change |= Change::ANIMATE;
        }
        self.options = incoming.options;
        self.selected = incoming.selected;
        self.action = incoming.action;
        self.frame = incoming.frame;
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.theme().body * cx.scale();
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let text = cx.text();
            let lines = self
                .options
                .iter()
                .map(|option| text.line(option, size, FontWeight::Medium))
                .collect();
            self.shaped = Some((size, lines));
        }
        let widest = self.shaped.as_ref().map_or(0.0, |(_, lines)| {
            lines.iter().map(TextLine::width).fold(0.0, f32::max)
        });
        let segment = widest.ceil() + 2.0 * cx.px(SEGMENT_PADDING);
        let content = Extent::new(
            segment * self.options.len() as f32,
            cx.theme().control_height * cx.scale(),
        );
        constraints.fit(self.frame, content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        painter.fill_rounded_rect(bounds, cx.px(cx.theme.radius.control), palette.high);
        let count = self.options.len().max(1) as f32;
        let segment = bounds.width as f32 / count;
        let inset = cx.px(KNOB_INSET).round() as i32;
        let t = self.painted_knob as f32 / 4096.0;
        let knob_x = bounds.x as f32 + segment * t;
        let knob = Rect::new(
            knob_x.round() as i32 + inset,
            bounds.y + inset,
            segment.round() as i32 - 2 * inset,
            bounds.height - 2 * inset,
        );
        let knob_radius = cx.px(cx.theme.radius.inner);
        let shadow = palette.shadow.with_alpha(palette.shadow.a * 0.6);
        painter.draw_shadow(
            knob.translate(0, cx.px(1.0).round() as i32),
            knob_radius,
            cx.px(3.0).round(),
            shadow,
        );
        painter.fill_rounded_rect_scaled(knob, knob_radius, self.pressable.scale(), palette.knob);
        let Some((_, lines)) = &self.shaped else {
            return;
        };
        for (index, line) in lines.iter().enumerate() {
            let x = bounds.x as f32 + segment * index as f32 + (segment - line.width()) / 2.0;
            let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
            // 选中块离这一段越近字越亮：拖着经过时一段段渐亮渐暗，而不是到一半突然换。
            let closeness = (1.0 - (t - index as f32).abs()).clamp(0.0, 1.0);
            line.draw(
                painter,
                cx.text,
                x.round() as i32,
                y,
                palette.muted.mix(palette.text, closeness),
            );
        }
    }

    fn reach(&self) -> f32 {
        SHADOW_REACH
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.action.clone() else {
            return Status::Ignored;
        };
        match *event {
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                // 按在选中块上就原地抓住；按在别的段，选中块先滑到指针下面。
                let pointer = self.position(x, cx.bounds());
                let knob = self.knob.value();
                let grab = if (pointer - knob).abs() <= 0.5 {
                    pointer - knob
                } else {
                    0.0
                };
                self.grab = Some(grab);
                self.pressable.press();
                self.knob.retune(FOLLOW);
                self.knob
                    .set_target((pointer - grab).clamp(0.0, self.last()));
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { x, .. } => match self.grab {
                Some(grab) => {
                    let target = (self.position(x, cx.bounds()) - grab).clamp(0.0, self.last());
                    self.knob.set_target(target);
                    Status::Handled
                }
                None => Status::Ignored,
            },
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } if self.grab.is_some() => {
                // 选中块停在哪段就选哪段（拖出控件外也按最近的那段）。
                self.grab = None;
                self.pressable.release();
                let chosen = self.knob.target().round();
                self.knob.retune(GLIDE);
                self.knob.set_target(chosen);
                if chosen as usize != self.selected {
                    cx.update(|app| action(app, chosen as usize));
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let pressed = self.pressable.animate(seconds);
        self.knob.step(seconds);
        let knob = quantize(self.knob.value());
        let change = pressed.change | Change::paint_if(&self.painted_knob, &knob);
        self.painted_knob = knob;
        Animation {
            change,
            running: pressed.running || !self.knob.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Segmented);
