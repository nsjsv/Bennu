//! 几张卡片里选一张（配色）：和能点的一行一样，悬停垫满窗口那一块悬停底、按下就选。选着的那张在内容右上角往里一点
//! 有一个强调色的小圆、里面白勾，像勾选框打勾一样弹出来；换一张时旧的平平地缩掉、新的弹出来。卡片自己不垫底色：
//! 只亮一档的底和没选的差不多，一眼分不出（「选中和没选一眼分得出」）。

use std::rc::Rc;

use tondo::{accesskit, Painter, PointerButton, PointerShape, Rect, Spring};

use super::icon::{draw_icon, Icon};
use super::jelly::BOUNCE;
use super::press::{hand, quantize, Pressable, GLIDE};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Pressed, Status, Widget,
};

/// 勾的小圆多大、离内容右上角往里多远、里面的勾多大（逻辑像素）。
const BADGE: f32 = 20.0;
const BADGE_INSET: f32 = 6.0;
const CHECK: f32 = 14.0;

type Action<S> = Rc<dyn Fn(&mut S)>;

pub struct OptionCard<S: 'static> {
    chosen: bool,
    padding: f32,
    on_press: Option<Action<S>>,
    /// 新描述带来的内容，交给树以后就空了。
    content: Option<Element<S>>,
    /// 浮层里自己画的悬停底（窗口里由悬停底垫）。
    pressable: Pressable,
}

/// 写着 `content` 的一张卡片，`chosen` 时是选着的那张。
pub fn option_card<S: 'static>(content: impl Into<Element<S>>, chosen: bool) -> OptionCard<S> {
    OptionCard {
        chosen,
        padding: 0.0,
        on_press: None,
        content: Some(content.into()),
        pressable: Pressable::new(),
    }
}

impl<S: 'static> OptionCard<S> {
    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_press = Some(Rc::new(action));
        self
    }

    /// 内容离卡片边多远（逻辑像素）：悬停底比内容宽出这么多。
    pub fn padding(mut self, logical: f32) -> Self {
        self.padding = logical;
        self
    }
}

impl<S: 'static> From<OptionCard<S>> for Element<S> {
    fn from(mut card: OptionCard<S>) -> Self {
        let content = card.content.take().expect("刚建好");
        // 勾画在内容上面：排在后面的子控件后画。
        let badge = Element::new(Badge::new(card.chosen));
        Element::with_children(card, vec![content, badge])
    }
}

impl<S: 'static> Widget<S> for OptionCard<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: OptionCard<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.padding, &incoming.padding);
        if incoming.chosen != self.chosen {
            change |= Change::ACCESS;
        }
        self.chosen = incoming.chosen;
        self.padding = incoming.padding;
        self.on_press = incoming.on_press;
        change
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let [content, badge] = cx.children()[..] else {
            unreachable!("内容和勾");
        };
        let padding = cx.px(self.padding).round();
        let inner = Constraints::new(
            (constraints.max.width - 2.0 * padding).max(0.0),
            (constraints.max.height - 2.0 * padding).max(0.0),
        );
        let size = cx.measure(content, inner);
        let outer = Extent::new(
            (size.width + 2.0 * padding).max(constraints.min.width),
            (size.height + 2.0 * padding).max(constraints.min.height),
        );
        // 内容横着居中；勾贴着内容（缩略图）的右上角往里。
        let x = ((outer.width - size.width) / 2.0).round();
        cx.place(content, x, padding);
        let side = cx.px(BADGE).round();
        cx.measure(badge, Constraints::tight(side, side));
        cx.place(
            badge,
            x + size.width - cx.px(BADGE_INSET).round() - side,
            padding + cx.px(BADGE_INSET).round(),
        );
        outer
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.on_press
            .as_ref()
            .map(|_| Spot::filling(bounds, theme.radius.panel, scale))
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let alpha = self.pressable.hover_amount();
        if alpha == 0.0 || cx.glow_covers_hover() {
            return;
        }
        painter.fill_rounded_rect(
            cx.bounds,
            cx.px(cx.theme.radius.panel),
            cx.theme.palette.state_layer(0.07 * alpha),
        );
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.on_press.clone() else {
            return Status::Ignored;
        };
        match event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            }
            | Event::Activate(Pressed::Itself) => {
                cx.update(|app| action(app));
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

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pressable.animate(seconds)
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.on_press.is_some())
    }

    fn focusable(&self) -> bool {
        self.on_press.is_some()
    }

    /// 单选按钮，名字是里面的字（配色名）。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::RadioButton);
        node.set_toggled(match self.chosen {
            true => accesskit::Toggled::True,
            false => accesskit::Toggled::False,
        });
        if self.on_press.is_some() {
            node.add_action(accesskit::Action::Click);
        }
        Some(node)
    }
}

/// 选着的那张上的勾：强调色的小圆、白勾，按长出来几成绕中心缩放。
struct Badge {
    shown: bool,
    /// 0 → 1：长出来几成（弹出来时冲过头）。
    grow: Spring,
    /// 画的照它（×4096，见 [`quantize`]）：变不到一档不重画。
    grown: i32,
}

impl Badge {
    /// 刚出现时直接是那个样子（打开页面时选着的不弹）。
    fn new(shown: bool) -> Self {
        let grow = Spring::new(f64::from(u8::from(shown)), BOUNCE);
        Self {
            shown,
            grown: quantize(grow.value()),
            grow,
        }
    }
}

impl<S: 'static> Widget<S> for Badge {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Badge = newer(newer_widget);
        if incoming.shown == self.shown {
            return Change::NONE;
        }
        self.shown = incoming.shown;
        // 弹出来时 Q 弹，收起平平地缩掉。
        self.grow.retune(match self.shown {
            true => BOUNCE,
            false => GLIDE,
        });
        self.grow.set_target(f64::from(u8::from(self.shown)));
        Change::ANIMATE
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.grow.step(seconds);
        let grown = quantize(self.grow.value());
        let change = Change::paint_if(&self.grown, &grown);
        self.grown = grown;
        Animation {
            change,
            running: !self.grow.is_settled(),
            ..Animation::IDLE
        }
    }

    fn reach(&self) -> f32 {
        // 弹出来时冲过头大出去的那一点。
        BADGE * 0.15
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let grown = (self.grown as f32 / 4096.0).max(0.0);
        if grown == 0.0 {
            return;
        }
        let palette = &cx.theme.palette;
        let rect = cx.bounds;
        painter.fill_rounded_rect_scaled(
            rect,
            rect.width as f32 / 2.0,
            (grown, grown),
            palette.accent,
        );
        let side = (cx.px(CHECK) * grown.min(1.0)).round() as i32;
        let frame = Rect::new(
            rect.x + (rect.width - side) / 2,
            rect.y + (rect.height - side) / 2,
            side,
            side,
        );
        draw_icon(painter, &Icon::Check, frame, palette.on_accent);
    }
}
