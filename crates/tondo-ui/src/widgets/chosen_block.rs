//! 选着的那个底下垫着的一块（导航、标签条、停靠栏叠着的标签）。在一排里的（[`ChosenBlock`]）换了选着的就滑过去，走的时候
//! 拉长、到了晃一下；选着的那个自己挪了、变宽了，跟着它；没有选着的了在原处淡掉。

use tondo::Painter;

use super::appear::Appear;
use super::jelly::JellySpan;
use crate::theme::Tone;
use crate::tree::NodeId;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

/// 弹簧算的是几个这么长（物理像素）：直接按像素算，最后看不出来的那一点还要走很久。
const UNIT: f64 = 100.0;

pub(super) struct ChosenBlock {
    /// 垫在谁底下，上次画的左右两头（物理像素，从这一排的左边算）。
    under: Option<(NodeId, f32, f32)>,
    /// 两头离选着的那个的两头还有多远，单位是 [`UNIT`]。
    behind: JellySpan,
    appear: Appear,
}

impl ChosenBlock {
    pub(super) fn new() -> Self {
        Self {
            under: None,
            behind: JellySpan::new(0.0, 0.0),
            appear: Appear::shown(),
        }
    }

    /// 现在选着的是 `chosen`，它占着 `left..right`：这一帧画的左右两头。
    pub(super) fn follow(&mut self, chosen: NodeId, left: f32, right: f32) -> (f32, f32) {
        if let Some((_, from, to)) = self.under.filter(|(before, ..)| *before != chosen) {
            let away = |drawn: f32, edge: f32| f64::from(drawn - edge) / UNIT;
            self.behind.set_own_length(away(to, from));
            self.behind.jump_to(away(from, left), away(to, right));
            self.behind.move_to(0.0, 0.0);
        }
        let (start, end) = self.behind.edges();
        let drawn = |edge: f32, behind: f64| edge + (behind * UNIT) as f32;
        let (left, right) = (drawn(left, start).round(), drawn(right, end).round());
        self.under = Some((chosen, left, right));
        self.appear.come();
        (left, right)
    }

    /// 没有选着的了：留在原处淡掉。淡完再选上时在那里淡出来，不从老地方滑过去。
    pub(super) fn leave(&mut self) -> (f32, f32) {
        self.appear.leave();
        match self.under.filter(|_| !self.appear.is_settled()) {
            Some((_, left, right)) => (left, right),
            None => {
                self.under = None;
                self.appear = Appear::hidden();
                (0.0, 0.0)
            }
        }
    }

    pub(super) fn opacity(&self) -> f32 {
        self.appear.look().opacity()
    }

    pub(super) fn is_settled(&self) -> bool {
        self.behind.is_settled() && self.appear.is_settled()
    }

    /// 推一帧。返回这之前在不在动。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let moving = !self.is_settled();
        self.behind.step(seconds);
        self.appear.step(seconds);
        moving
    }
}

/// 那一块的样子：占满给它的地方。摆在各项前面，垫在它们底下。
pub(super) struct BlockCard(pub(super) Tone);

impl<S: 'static> Widget<S> for BlockCard {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let BlockCard(tone) = newer(newer_widget);
        let change = Change::paint_if(&self.0, &tone);
        self.0 = tone;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let radius = cx.px(cx.theme.radius.control);
        let color = cx.theme.palette.tone(self.0);
        cx.lay(painter, cx.bounds, radius, color, 1.0);
    }
}
