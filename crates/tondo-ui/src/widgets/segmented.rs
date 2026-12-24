//! 分段：几段里选一段。选中块能按住拖，跟着指针走，在哪段松手选哪段。

use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role, Toggled};
use tondo::{FontWeight, Key, Painter, PointerButton, PointerShape, Rect, TextLine};

use super::jelly::JellySpan;
use super::press::{hand, Pressable};
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{
    access_rect, newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Pressed,
    Status, Widget,
};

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
    /// 选中块的左右两头在第几段（小数：拖动、滑动中途；走的时候拉长）。
    knob: JellySpan,
    painted_knob: (i32, i32),
    /// 正在拖：按下的地方离选中块中心几段。
    grab: Option<f64>,
}

/// 几段里选一段：`segmented(["列表", "图标", "分栏"], 0)`。
pub fn segmented<S: 'static, L: Into<String>>(
    options: impl IntoIterator<Item = L>,
    selected: usize,
) -> Segmented<S> {
    let options: Vec<String> = options.into_iter().map(Into::into).collect();
    let knob = JellySpan::new(selected as f64, selected as f64 + 1.0);
    Segmented {
        options,
        selected,
        action: None,
        frame: Frame::default(),
        shaped: None,
        pressable: Pressable::new(),
        painted_knob: knob.look(),
        knob,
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

    /// 选中块现在在第几段（小数，按它两头的中间算）。
    fn knob_position(&self) -> f64 {
        let (start, end) = self.knob.edges();
        (start + end) / 2.0 - 0.5
    }

    /// 指针在 `x` 时选中块中心对着第几段（小数）。
    fn position(&self, x: f64, bounds: Rect) -> f64 {
        let count = self.options.len().max(1) as f64;
        let segment = f64::from(bounds.width) / count;
        ((x - f64::from(bounds.x)) / segment - 0.5).clamp(-0.5, count - 0.5)
    }
}

impl<S: 'static> Widget<S> for Segmented<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        Some(Node::new(Role::RadioGroup))
    }

    /// 一段一个单选按钮，各占一样宽。
    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        let bounds = cx.bounds();
        let count = self.options.len().max(1) as i32;
        self.options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let mut node = Node::new(Role::RadioButton);
                node.set_label(option.as_str());
                node.set_toggled(match index == self.selected {
                    true => Toggled::True,
                    false => Toggled::False,
                });
                let left = bounds.x + bounds.width * index as i32 / count;
                let right = bounds.x + bounds.width * (index as i32 + 1) / count;
                node.set_bounds(access_rect(Rect::new(
                    left,
                    bounds.y,
                    right - left,
                    bounds.height,
                )));
                if self.action.is_some() {
                    node.add_action(Action::Click);
                }
                node
            })
            .collect()
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Segmented<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.frame, &incoming.frame);
        if self.options != incoming.options {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        // 显示的永远是应用里的值：松手后应用没改，选中块滑回原来那段。
        let selected = incoming.selected as f64;
        if self.grab.is_none() && self.knob.target().0 != selected {
            self.knob.move_to(selected, selected + 1.0);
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
        let size = cx.font_px(cx.theme().text.body);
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
        // 冲到头上就挤在那里，不伸出轨道。
        let (from, to) = (
            (self.painted_knob.0 as f32 / 4096.0).max(0.0),
            (self.painted_knob.1 as f32 / 4096.0).min(count),
        );
        let t = (from + to) / 2.0 - 0.5;
        // 两头不一起走：走的时候拉长，到了晃一下；按下时绕中心缩小，松手弹开。
        let (left, right) = (
            bounds.x as f32 + segment * from + inset as f32,
            bounds.x as f32 + segment * to - inset as f32,
        );
        let (top, bottom) = ((bounds.y + inset) as f32, (bounds.bottom() - inset) as f32);
        let knob = Rect::from_edges(
            left.round() as i32,
            top as i32,
            right.round() as i32,
            bottom as i32,
        );
        let scale = self.pressable.scale(knob, cx.scale);
        let (middle_x, middle_y) = ((left + right) / 2.0, (top + bottom) / 2.0);
        let (half_width, half_height) =
            ((right - left) / 2.0 * scale, (bottom - top) / 2.0 * scale);
        let edges = [
            middle_x - half_width,
            middle_y - half_height,
            middle_x + half_width,
            middle_y + half_height,
        ];
        let knob_radius = cx.px(cx.theme.radius.inner) * scale;
        // 影子跟着按下缩小的块：影子只画在块外面，按原大画的话块缩小后中间空出一道缝，影子成了一圈框。
        let shadow = palette.shadow.with_alpha(palette.shadow.a * 0.6);
        painter.draw_shadow(
            Rect::from_edges(
                edges[0].round() as i32,
                edges[1].round() as i32,
                edges[2].round() as i32,
                edges[3].round() as i32,
            ),
            cx.px(1.0).round() as i32,
            knob_radius,
            cx.px(3.0).round(),
            shadow,
        );
        painter.fill_rounded_edges(edges, knob_radius, palette.knob);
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

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.action
            .as_ref()
            .map(|_| Spot::wrapping(bounds, theme.radius.control * scale, scale))
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.action.clone() else {
            return Status::Ignored;
        };
        if let Event::Activate(Pressed::Part(index)) = *event {
            if index != self.selected && index < self.options.len() {
                cx.update(|app| action(app, index));
            }
            return Status::Handled;
        }
        // 键盘：左右换到旁边那段，Home、End 到头。到头了再按不动，也不往上交（不翻到另一头去）。
        if let Event::Key(input) = event {
            let last = self.options.len().saturating_sub(1);
            let chosen = match input.key {
                Key::Left => self.selected.saturating_sub(1),
                Key::Right => (self.selected + 1).min(last),
                Key::Home => 0,
                Key::End => last,
                _ => return Status::Ignored,
            };
            if chosen != self.selected {
                cx.update(|app| action(app, chosen));
            }
            return Status::Handled;
        }
        match *event {
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                // 按在选中块上就原地抓住；按在别的段，选中块先滑到指针下面。
                let pointer = self.position(x, cx.bounds());
                let knob = self.knob_position();
                let grab = if (pointer - knob).abs() <= 0.5 {
                    pointer - knob
                } else {
                    0.0
                };
                self.grab = Some(grab);
                self.pressable.press();
                let target = (pointer - grab).clamp(0.0, self.last());
                self.knob.follow(target, target + 1.0);
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { x, .. } => match self.grab {
                Some(grab) => {
                    let target = (self.position(x, cx.bounds()) - grab).clamp(0.0, self.last());
                    self.knob.follow(target, target + 1.0);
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
                let chosen = self.knob.target().0.round();
                self.knob.move_to(chosen, chosen + 1.0);
                if chosen as usize != self.selected {
                    cx.update(|app| action(app, chosen as usize));
                }
                Status::Handled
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
        self.knob.step(seconds);
        let knob = self.knob.look();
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
