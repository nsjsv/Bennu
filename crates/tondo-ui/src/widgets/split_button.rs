//! 跟在输入框后面的确定按钮（2026-12-15 用户：「确定按钮跟果冻一下从位置上切开的那种效果」）：改了以后框往回缩，
//! 让出来的地方还连着框、是同一块料，像框的尾巴被拉长了；缩到最里（正要弹回来）那一下断开：断下来的那块像果冻
//! 一样弹着缩成按钮的大小，连着的那截越拉越细断掉，一断开字就出来。停稳以后换成一个真按钮，悬停、按下和别的按钮一样。
//! 交了反过来：字淡掉，按钮贴回框上、变回框那么高，被框吞回去。
//!
//! 普通按钮和输入框是同一种底色、同样的圆角，切下来的那块和框接得上（窗口的悬停底包着控件时框不自己变亮）。
//! 放在不加间距的一排里，紧跟在占满的单行输入框后面：间距由它带着撑开、收起。收好了从树里拿掉。

use std::rc::Rc;

use tondo::{FontWeight, Painter, Spring, TextLine};

use super::button::button;
use super::jelly::{pop_scale, JellyPop, BOUNCE};
use super::press::GLIDE;
use super::text_input::HEIGHT as FIELD_HEIGHT;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, PaintCx, Widget};

/// 点了以后对应用做的事。
type Action<S> = Rc<dyn Fn(&mut S)>;

pub struct SplitButton<S: 'static> {
    label: String,
    shown: bool,
    on_press: Option<Action<S>>,
    /// 和前面的框隔开多远（逻辑像素）。
    gap: f32,
    /// 0 → 1：框让出来了几成。出来时冲过头再弹回，缩到最里那一下断开。
    open: Spring,
    /// 0 连着框（占满让出来的地方、和框一样高）→ 1 断开成按钮。
    apart: Spring,
    /// 断开那一下的果冻：按钮的宽、高按几倍画（右边贴着不动）。
    pop: JellyPop,
    /// 上次排版量到的（物理像素）。
    sizes: Sizes,
    /// 自己画着的时候用的字，和按钮里的一样排。
    shaped: Option<(f32, TextLine)>,
    painted: Look,
}

#[derive(Clone, Copy, Debug, Default)]
struct Sizes {
    gap: f32,
    width: f32,
    height: f32,
    field: f32,
    radius: f32,
    /// 圆角多大（逻辑像素）：连着的那截伸进框里这么远，盖住框尾巴上的圆角。
    corner: f32,
}

/// 断开到这么多成字就全出来了。
const INKED: f32 = 0.4;

/// 看得出的样子（画的、排的都照它）：变了才重画，占的宽变了还要重排；弹簧尾巴上挪不到一档的那些帧不重画。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    /// 占多宽（整像素）。
    width: i32,
    /// 断下来那块的左边离自己左边多远、多高，连着的那截多粗（按 1/8 像素，画在小数像素上）。
    left: i32,
    piece: i32,
    neck: i32,
    /// 字多浓（按 1/255）。
    ink: u8,
    /// 换成真按钮了：自己不画。
    settled: bool,
}

/// 写着 `label` 的确定按钮：`shown` 时从前面的输入框尾巴上扯下来，不然吞回去。刚出现时直接是 `shown` 的样子。
pub fn split_button<S: 'static>(label: impl Into<String>, shown: bool) -> SplitButton<S> {
    let at = f64::from(u8::from(shown));
    SplitButton {
        label: label.into(),
        shown,
        on_press: None,
        gap: 0.0,
        open: Spring::new(at, GLIDE),
        apart: Spring::new(at, GLIDE),
        pop: JellyPop::released(1.0, 1.0),
        sizes: Sizes::default(),
        shaped: None,
        painted: Look::default(),
    }
}

impl<S: 'static> SplitButton<S> {
    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_press = Some(Rc::new(action));
        self
    }

    /// 和前面的框隔开多远（逻辑像素）。
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
        self
    }

    /// 开着、正在扯、正在吞：看得见，要子控件。
    fn present(&self) -> bool {
        self.shown || self.painted.width > 0
    }

    fn look(&self) -> Look {
        let Sizes {
            gap,
            width,
            height,
            field,
            ..
        } = self.sizes;
        let slot = ((gap + width) * self.open.value().max(0.0) as f32).round();
        let apart = self.apart.value() as f32;
        let (wide, tall) = pop_scale(self.pop.look());
        let mix = |from: f32, to: f32| from + (to - from) * apart;
        let eighths = |value: f32| (value * 8.0).round() as i32;
        Look {
            width: slot as i32,
            // 连着时那块占满让出来的地方、和框一样高；断开以后照果冻的倍数缩向按钮的大小，右边贴着不动。
            left: eighths(mix(0.0, slot - width * wide)),
            piece: eighths(mix(field, height * tall)),
            // 连着的那截越断越细。一断开字就出来（断下来的头一帧就有八成多）：等断开过半才出字的话，头几帧断下来
            // 的是一块和框一样颜色、差不多一样高的空块，看着像框缺了一截（用户逐帧看视频时说「像框断下来的空块」）。
            // 吞回去时字留到快贴回框上才淡掉。
            neck: eighths(field * (1.0 - apart).clamp(0.0, 1.0).powi(2)),
            ink: ((apart / INKED).clamp(0.0, 1.0) * 255.0).round() as u8,
            settled: self.shown
                && self.apart.target() == 1.0
                && self.open.is_settled()
                && self.apart.is_settled()
                && self.pop.is_settled(),
        }
    }

    /// 缩到最里那一下断开：断下来的那块这时占满让出来的地方、和框一样高，按这个样子松手弹回按钮的大小。
    fn tear(&mut self) {
        let Sizes {
            gap,
            width,
            height,
            field,
            ..
        } = self.sizes;
        let stretched = (gap + width) * self.open.value() as f32;
        self.pop = JellyPop::released(f64::from(stretched / width), f64::from(field / height));
        self.pop.grow();
        self.apart.retune(BOUNCE);
        self.apart.set_target(1.0);
    }

    /// 画断下来的那块、连着的那截（方头伸进框和这块里，盖住两头的圆角）、字。
    fn draw_piece(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Look {
            left,
            piece,
            neck,
            ink,
            ..
        } = self.painted;
        let (bounds, radius) = (cx.bounds, self.sizes.radius);
        let unit = |eighths: i32| eighths as f32 / 8.0;
        let (edge, right) = (bounds.x as f32, bounds.right() as f32);
        let middle = bounds.y as f32 + bounds.height as f32 / 2.0;
        let (left, piece, neck) = (edge + unit(left), unit(piece), unit(neck));
        // 和框叠着的地方也是这一块料，不更深：连着垫的底一起换上去，不是再盖一层。
        let color = cx.theme.palette.high.laid_on(cx.ground);
        // 右头一直是整个的圆角：窄得放不下两边的圆角时（刚开始扯、快吞完）往框里多画一点（在框上、同一个颜色，
        // 伸进去的那截按 `reach` 裁到框的圆角那么远，碰不到字），看着是框的尾巴圆圆地伸出去、缩回来。
        let round = radius.min(piece / 2.0).max(0.0);
        let body = left.min(right - 2.0 * round);
        painter.replace_rounded_edges(
            [body, middle - piece / 2.0, right, middle + piece / 2.0],
            round,
            color,
        );
        if neck >= 0.5 {
            // 不伸过这块右头的圆角：原来伸到 `left + radius`，快吞完时这块比圆角还窄，方头露在外面（用户：「按钮
            // 消失的时候不会圆角」）。
            let reach = (left + round).min(right - round);
            painter.replace_rounded_edges(
                [
                    edge - radius,
                    middle - neck / 2.0,
                    reach,
                    middle + neck / 2.0,
                ],
                0.0,
                color,
            );
        }
        if let (Some((_, line)), true) = (&self.shaped, ink > 0) {
            let x = ((left + right - line.width()) / 2.0).round() as i32;
            let y = (middle - line.height() / 2.0).round() as i32;
            let text = cx.theme.palette.text;
            let alpha = text.a * f32::from(ink) / 255.0;
            line.draw(painter, cx.text, x, y, text.with_alpha(alpha));
        }
    }
}

impl<S: 'static> Widget<S> for SplitButton<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: SplitButton<S> = newer(newer_widget);
        let mut change =
            Change::layout_if(&(&self.label, self.gap), &(&incoming.label, incoming.gap));
        if self.label != incoming.label {
            self.shaped = None;
        }
        if incoming.shown != self.shown {
            // 出来：框弹着让开，先连着；吞回去：平平地贴回框上、缩没。
            self.open.retune(match incoming.shown {
                true => BOUNCE,
                false => GLIDE,
            });
            self.open.set_target(f64::from(u8::from(incoming.shown)));
            self.apart.retune(GLIDE);
            self.apart.set_target(0.0);
            change |= Change::ANIMATE | Change::PAINT;
        }
        self.label = incoming.label;
        self.shown = incoming.shown;
        self.on_press = incoming.on_press;
        self.gap = incoming.gap;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        if !self.present() {
            return Children::New(Vec::new());
        }
        let mut real = button(self.label.clone());
        if let Some(action) = self.on_press.clone() {
            real = real.on_press(move |app: &mut S| action(app));
        }
        Children::New(vec![real.into()])
    }

    fn reach(&self) -> f32 {
        self.sizes.corner
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        let natural = children.first().map(|real| cx.measure(*real, constraints));
        if let Some(natural) = natural {
            self.sizes = Sizes {
                gap: cx.px(self.gap),
                width: natural.width,
                height: natural.height,
                field: cx.px(FIELD_HEIGHT),
                radius: cx.px(cx.theme().radius.control),
                corner: cx.theme().radius.control,
            };
        }
        let size = cx.font_px(cx.theme().text.body);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            let line = cx.text().line(&self.label, size, FontWeight::Medium);
            self.shaped = Some((size, line));
        }
        self.painted = self.look();
        // 吞到一个像素都不占了：这就拿掉，不等下一次排版。
        let (Some(natural), true) = (natural, self.present()) else {
            if !children.is_empty() {
                cx.set_children(Vec::new());
            }
            return Extent::ZERO;
        };
        let real = children[0];
        let Sizes { field, height, .. } = self.sizes;
        let tall = field.max(height);
        // 真按钮一直摆在最后的地方；扯、吞的时候看不见，由自己画。
        cx.place(
            real,
            self.painted.width as f32 - natural.width,
            (tall - height) / 2.0,
        );
        cx.fade(real, f32::from(u8::from(self.painted.settled)));
        Extent::new(self.painted.width as f32, tall)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.painted.settled || self.painted.width == 0 {
            return;
        }
        self.draw_piece(painter, cx);
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.open.step(seconds);
        self.apart.step(seconds);
        self.pop.step(seconds);
        // 框缩到最里、正要弹回来：拉到头了，断开。
        let stretched = self.open.value() > 0.5 && self.open.velocity() <= 0.0;
        if self.shown && self.apart.target() == 0.0 && stretched {
            self.tear();
        }
        // 宽变了、换成真按钮了要重排；只是形状、字变了重画就行（画的照这一份）。
        let (before, look) = (self.painted, self.look());
        self.painted = look;
        let relayout = (before.width, before.settled) != (look.width, look.settled);
        let change = match (relayout, look != before) {
            (true, _) => Change::LAYOUT | Change::PAINT,
            (false, true) => Change::PAINT,
            (false, false) => Change::NONE,
        };
        Animation {
            change,
            running: !(self.open.is_settled() && self.apart.is_settled() && self.pop.is_settled()),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic SplitButton);

#[cfg(test)]
impl<S: 'static> SplitButton<S> {
    /// 测试看：拉到头断开了没有。
    pub(crate) fn torn(&self) -> bool {
        self.apart.target() == 1.0
    }
}
