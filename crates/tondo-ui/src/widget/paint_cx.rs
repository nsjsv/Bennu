//! 绘制时控件拿到的上下文，和画的时候共用的那一份。

use std::rc::Rc;

use tondo::{Color, Frost, Painter, Rect, TextSystem};

use crate::glow::Look;
use crate::theme::{Corner, Grounds, Theme, Tone};
use crate::tree::NodeId;

/// 排版、绘制都要用到的东西：字体、主题、缩放。
pub struct Shared {
    pub text: TextSystem,
    pub theme: Theme,
    pub scale: f32,
    /// 系统的字体缩放（[`tondo::SystemSettings::text_scale`]）：排字时乘上。
    pub text_scale: f32,
    /// 应用给的框架用字（[`crate::App::labels`]）。
    pub labels: Rc<crate::Labels>,
    /// 垫在最底下的几种底，透明窗口的带透明度。
    pub(crate) grounds: Grounds,
    /// 透明的地方透得出后面（[`tondo::WindowState::composited`]）。
    pub(crate) composited: bool,
    /// 正在画的地方垫着什么底（[`Widget::ground`]）。
    pub(crate) ground: Color,
    pub(crate) pictures: crate::widgets::picture::ScaledPictures,
    /// 正在画的地方归不归窗口那一块悬停底管，它这一帧什么样。
    pub(crate) underglow: Underglow,
    /// 窗口那一块悬停底这一帧什么样，不管正画着哪里。
    pub(crate) window_glow: Option<Look>,
    /// 这次重画里底下没变的那块玻璃：用画布上糊好的那一份（[`Tree::take_damage`]）。
    pub(crate) kept_glass: Option<NodeId>,
    /// 拖进这个窗口来的东西是谁拖的（[`LayoutCx::incoming_drag`]）。
    pub(crate) incoming_drag: Option<tondo::DragOrigin>,
}

/// 画的时候窗口那一块悬停底（[`crate::glow`]）在不在。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Underglow {
    /// 浮层、弹出面、拖着走的图：不归它管，控件自己画悬停底。
    Absent,
    /// 窗口里：悬停底归它管；`None` 是这一帧不画（在家、淡没了）。
    Window(Option<Look>),
}

impl Shared {
    /// 画浮层、拖着走的图这些不归悬停底管的：画的时候先拿开它。
    /// 画垫着 `ground` 的那些。
    pub(crate) fn on_ground<R>(&mut self, ground: Color, paint: impl FnOnce(&mut Self) -> R) -> R {
        let outer = std::mem::replace(&mut self.ground, ground);
        let painted = paint(self);
        self.ground = outer;
        painted
    }

    /// 画整块淡着的一组：先画在一层透明的上面，再盖到底下已经画好的底上。组里的底留着透明，露出来的正是那块
    /// 底；再垫一遍的话，半透明的底叠成两层，淡完那一下又变回一层，会闪。
    pub(crate) fn see_through<R>(&mut self, paint: impl FnOnce(&mut Self) -> R) -> R {
        let sheet = std::mem::replace(&mut self.grounds.sheet, Color::TRANSPARENT);
        let painted = self.on_ground(Color::TRANSPARENT, paint);
        self.grounds.sheet = sheet;
        painted
    }

    /// `below` 上面再垫了 `tone`，这时底是什么颜色：纸和悬浮的侧栏是换上去的，别的是叠上去的。
    pub(crate) fn ground_color(&self, tone: Tone, below: Color) -> Color {
        match tone {
            Tone::Sheet => self.grounds.sheet,
            Tone::Rail => self.grounds.rail,
            tone => self.theme.palette.tone(tone).laid_on(below),
        }
    }

    pub(crate) fn without_glow<R>(&mut self, paint: impl FnOnce(&mut Self) -> R) -> R {
        let underglow = std::mem::replace(&mut self.underglow, Underglow::Absent);
        let painted = paint(self);
        self.underglow = underglow;
        painted
    }
}

/// 绘制时控件拿到的。
pub struct PaintCx<'a> {
    pub text: &'a mut TextSystem,
    pub theme: &'a Theme,
    pub scale: f32,
    /// 这个控件垫在什么底上（[`Widget::ground`]）。
    pub ground: Color,
    /// 它底下还露着别的（[`LayoutCx::lay_over`]、[`Widget::floats`]）。
    pub(crate) laid_over: bool,
    /// 它是滚动区：在哪里自己清底（[`Tree::own_ground`]）。
    pub(crate) own_ground: Rect,
    /// 垫在最底下的几种底。
    pub(crate) grounds: Grounds,
    /// 透明的地方透得出后面（[`tondo::WindowState::composited`]）。
    pub(crate) composited: bool,
    /// 这个控件的范围（物理像素，已对齐到整像素）。
    pub bounds: Rect,
    pub(crate) underglow: Underglow,
    /// 它是玻璃，画布上糊好的那一份还能用。
    pub(crate) keeps_glass: bool,
}

impl PaintCx<'_> {
    pub fn px(&self, logical: f32) -> f32 {
        logical * self.scale
    }

    /// [`Overflow::Scroll`] 的控件先把自己清成垫着的底，重画就能从它画起，不画它后面的。底下还露着别的（正在淡掉的
    /// 旧内容，[`LayoutCx::lay_over`]；滑到悬浮的侧栏底下的）时不清，圆角弯着的地方也不清（[`Widget::straight_part`]）。
    pub(crate) fn lay_ground(&self, painter: &mut Painter) {
        painter.clear(self.own_ground, self.ground);
    }

    /// `area`（圆角 `radius`，物理像素）是一块玻璃 `frost`：底下的变了才重新糊。
    pub(crate) fn lay_glass(&self, painter: &mut Painter, area: Rect, radius: f32, frost: Frost) {
        match self.keeps_glass {
            true => painter.blur_again(area, radius, frost),
            false => painter.blur_behind(area, radius, frost),
        }
    }

    /// 在垫着的底上放一层 `layer`（选中的淡底）：整块换成叠好的颜色。滑动时两块叠在一起、垫在下面的条纹和悬停底，
    /// 都不会让它更深。淡入淡出时 `strength` 不到 1：条纹露出剩下的几成。
    pub(crate) fn lay(
        &self,
        painter: &mut Painter,
        rect: Rect,
        radius: f32,
        layer: Color,
        strength: f32,
    ) {
        let color = layer.laid_on(self.ground);
        painter.replace_rounded_rect_partly(rect, radius, color, strength);
    }

    /// 悬停底归窗口那一块管（[`crate::glow`]）：给了 [`Widget::hover_spot`] 的控件不画自己的悬停底。
    /// 浮层、弹出面里的照旧自己画。
    pub fn glow_covers_hover(&self) -> bool {
        matches!(self.underglow, Underglow::Window(_))
    }

    /// `corner` 这一档画在自己的范围上是多大（物理像素）：[`Corner::Round`] 是短边的一半。
    pub fn corner(&self, corner: Corner) -> f32 {
        let half = self.bounds.width.min(self.bounds.height) as f32 / 2.0;
        self.px(self.theme.radius.of(corner)).min(half)
    }

    /// 带底色的控件画完自己的底（圆角是 `corner`）接着调：窗口那一块悬停底画在这上面、内容底下，只画在底里面。
    /// 圆角外面露出来的是后面的底，后面那层已经画过悬停底，再画一遍角上就深一块（圆头像变成方的）。
    pub fn paint_glow(&self, painter: &mut Painter, corner: Corner) {
        if let Underglow::Window(Some(look)) = self.underglow {
            painter.rounded(self.bounds, self.corner(corner), |painter| {
                look.paint(painter, self.bounds, self.theme, 1.0);
            });
        }
    }

    /// 同 [`Self::paint_glow`]，底是方的一块 `area`。
    pub(crate) fn paint_glow_in(&self, painter: &mut Painter, area: Rect) {
        if let Underglow::Window(Some(look)) = self.underglow {
            look.paint(painter, area, self.theme, 1.0);
        }
    }

    /// [`Self::lay_ground`] 清底时盖掉的悬停底在 `area` 里补上。没清的地方，垫底的那个已经画着，再画一遍就深了。
    pub(crate) fn restore_glow(&self, painter: &mut Painter, area: Rect) {
        self.paint_glow_in(painter, area.intersect(self.own_ground));
    }
}
