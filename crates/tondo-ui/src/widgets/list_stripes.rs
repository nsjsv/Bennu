//! 隔行的底色（[`List::striped`]）：按位置画在条目底下，不是条目自己的。展开、收起、插进来几项时条纹停在原处，
//! 条目在上面滑；最后一项下面空着的地方没有，多了少了几行时底边跟着最后一行
//! 一起滑过去。分了组的，每组从头数起。

use tondo::{Painter, Rect, Spring, SpringParams};

use super::motion::Rearrangement;
use super::List;
use crate::widget::{PaintCx, Widget};

/// 正文色的淡色：比悬停的那一层还淡，悬停、选中盖在上面照样分得出。
const STRIPE: f32 = 0.035;

/// 条纹的底边正从 `from` 滑到 `to`（内容里的高度，逻辑像素），和换位置的条目一样快。
pub(super) struct Reach {
    from: f64,
    to: f64,
    progress: Spring,
}

impl<S: 'static> List<S> {
    /// 隔一行垫一层淡底，一行很宽时眼睛跟得住。
    pub fn striped(mut self) -> Self {
        self.striped = true;
        self
    }

    /// 条纹从哪儿画起，离列表的左上角多远。
    pub(super) fn stripes_origin(&self) -> Option<(i32, i32)> {
        let across = self.table().map_or(0, |table| table.across.pixel_offset());
        self.striped.then(|| {
            (
                -(across as i32),
                self.pinned - self.scroller.pixel_offset() as i32,
            )
        })
    }

    /// 条纹现在画到多高。
    pub(super) fn stripes_end(&self) -> f64 {
        match &self.reach {
            Some(reach) => reach.from + (reach.to - reach.from) * reach.progress.value(),
            None => self.lines.height(),
        }
    }

    /// 排好了新的各行：条目滑着换位置时底边从原来的 `before` 滑过去。看得见的那一段下边（`bottom`）以外的不用走，
    /// 不然几百行一闪就过去了。
    pub(super) fn extend_stripes(&mut self, before: f64, bottom: f64, moved: Rearrangement) {
        let height = self.lines.height();
        // 抽屉走多远，底边也走多远。
        let (from, to) = match moved {
            Rearrangement::Folded(_) => {
                let by = self.motion.drawer() / f64::from(self.scroller.scale());
                (before.min(height + by), height.min(before + by))
            }
            _ => (before.min(bottom), height.min(bottom)),
        };
        match moved {
            Rearrangement::Unchanged => {
                // 滑到半路又在后面添了几行：直接到。
                if self.reach.as_ref().is_some_and(|reach| reach.to > height) {
                    self.reach = None;
                }
            }
            Rearrangement::Folded(_) | Rearrangement::Reordered | Rearrangement::Restyled
                if self.striped && from != to =>
            {
                let mut progress = Spring::new(0.0, SpringParams::REARRANGE);
                progress.set_target(1.0);
                self.reach = Some(Reach { from, to, progress });
            }
            Rearrangement::Folded(_) | Rearrangement::Reordered | Rearrangement::Restyled => {
                self.reach = None
            }
        }
    }

    /// 推进底边，返回它动没动。
    pub(super) fn step_stripes(&mut self, seconds: f64) -> bool {
        let Some(reach) = &mut self.reach else {
            return false;
        };
        reach.progress.step(seconds);
        if reach.progress.is_settled() {
            self.reach = None;
        }
        true
    }

    pub(super) fn paint_stripes(&self, painter: &mut Painter, cx: &PaintCx<'_>) {
        let Some((left, top_of_rows)) = self.stripes_origin() else {
            return;
        };
        let area = self.scroll_area(cx.bounds);
        let scale = f64::from(cx.px(1.0));
        let offset = self.scroller.pixel_offset();
        let left = cx.bounds.x + left;
        let right = left + self.cell_pixels.round() as i32;
        let radius = cx.px(cx.theme.radius.row);
        let color = cx.theme.palette.state_layer(STRIPE);
        let mut inside = painter.clipped(area);
        let shown = offset as f64 / scale..(offset as f64 + f64::from(area.height)) / scale;
        let end = self.stripes_end();
        for (top, bottom) in self.lines.every_other_row(shown, end) {
            let y = |edge: f64| cx.bounds.y + top_of_rows + (edge * scale).round() as i32;
            let stripe = Rect::from_edges(left, y(top), right, y(bottom.min(end)));
            let radius = radius.min(stripe.height as f32 / 2.0);
            inside.fill_rounded_rect(stripe, radius, color);
        }
    }
}
