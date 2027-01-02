//! 隔行的底色（[`List::striped`]）：按位置画在条目底下，不是条目自己的。展开、收起、插进来几项时条纹停在原处，
//! 条目在上面滑；最后一项下面空着的地方没有，多了少了几行时底边跟着最后一行
//! 一起滑过去。分了组的，每组从头数起。

use tondo::{Painter, Rect, Spring, SpringParams};

use super::lines::Lines;
use super::motion::Rearrangement;
use super::List;
use crate::widget::{PaintCx, Widget};

/// 正文色的淡色：比悬停的那一层还淡，悬停、选中盖在上面照样分得出。
const STRIPE: f32 = 0.035;

/// 条纹的底边正从 `from` 滑到 `to`（内容里的高度，逻辑像素），和换位置的条目一样快。
pub(super) struct Reach {
    from: f64,
    to: f64,
    restyle: Option<Restyle>,
    progress: Spring,
}

/// 换了显示方式时原来的条纹怎么变成新的。
enum Restyle {
    Stretched(Stretch),
    /// 分了组、不分了，隔行从哪里数起不一样：原来的淡掉，新的淡出来。
    Faded(Stripes),
}

/// 行变高、变矮了（放大、缩小）：条纹跟着条目一起从原来的高矮、原来的地方变过来。
#[derive(Clone, Copy)]
struct Stretch {
    /// 原来一行是现在的几倍高。
    rows: f64,
    /// 原来从哪儿画起，离列表顶上多远（物理像素）。
    top: f64,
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
    pub(super) fn extend_stripes(
        &mut self,
        before: Option<Stripes>,
        bottom: f64,
        moved: Rearrangement,
    ) {
        let Some(stripes) = before else {
            self.reach = None;
            return;
        };
        let (height, before) = (self.lines.height(), stripes.end);
        // 抽屉走多远，底边也走多远。
        let (from, to) = match moved {
            Rearrangement::Folded(_) => {
                let by = self.motion.drawer() / f64::from(self.scroller.scale());
                (before.min(height + by), height.min(before + by))
            }
            Rearrangement::Restyled => (height, height),
            Rearrangement::Unchanged | Rearrangement::Arrived | Rearrangement::Reordered => {
                (before.min(bottom), height.min(bottom))
            }
        };
        match moved {
            Rearrangement::Unchanged | Rearrangement::Arrived => {
                // 滑到半路又在后面添了几行：直接到。
                if self.reach.as_ref().is_some_and(|reach| reach.to > height) {
                    self.reach = None;
                }
            }
            Rearrangement::Folded(_) | Rearrangement::Reordered if from == to => self.reach = None,
            Rearrangement::Folded(_) | Rearrangement::Reordered | Rearrangement::Restyled => {
                let rows = stripes.stretched * stripes.lines.row_height() / self.lines.row_height();
                let top = f64::from(stripes.origin.1);
                let restyle = (moved == Rearrangement::Restyled).then_some(match rows == 1.0 {
                    true => Restyle::Faded(stripes),
                    false => Restyle::Stretched(Stretch { rows, top }),
                });
                let mut progress = Spring::new(0.0, SpringParams::REARRANGE);
                progress.set_target(1.0);
                self.reach = Some(Reach {
                    from,
                    to,
                    restyle,
                    progress,
                });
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

    /// 现在画着的条纹。
    pub(super) fn stripes(&self) -> Option<Stripes> {
        let (left, top) = self.stripes_origin()?;
        let (mut origin, mut stretched) = ((left, top), 1.0);
        if let Some((Restyle::Stretched(stretch), progress)) = self.restyling_stripes() {
            let now = |from: f64, to: f64| from + (to - from) * progress;
            origin.1 = now(stretch.top, f64::from(top)).round() as i32;
            stretched = now(stretch.rows, 1.0);
        }
        Some(Stripes {
            origin,
            stretched,
            width: self.cell_pixels.round() as i32,
            lines: self.lines.clone(),
            end: self.stripes_end(),
        })
    }

    /// 正换着显示方式的条纹，走了几成。
    fn restyling_stripes(&self) -> Option<(&Restyle, f64)> {
        let reach = self.reach.as_ref()?;
        Some((reach.restyle.as_ref()?, reach.progress.value()))
    }

    pub(super) fn paint_stripes(&self, painter: &mut Painter, cx: &PaintCx<'_>) {
        let shed = self.dress.shed_stripes();
        let Some(stripes) = shed.cloned().or_else(|| self.stripes()) else {
            return;
        };
        let area = self.scroll_area(cx.bounds);
        let strength = self.dress.shown() as f32;
        let painter = &mut painter.clipped(area);
        let came = match self.restyling_stripes() {
            Some((Restyle::Faded(before), came)) => {
                let came = came.clamp(0.0, 1.0) as f32;
                before.paint(painter, cx, area, strength * (1.0 - came));
                came
            }
            Some((Restyle::Stretched(_), _)) | None => 1.0,
        };
        stripes.paint(painter, cx, area, strength * came);
    }
}

/// 画出来的一片条纹：从哪儿画起（离列表的左上角多远）、多宽、按哪几行隔、画到多高（内容里的高度，逻辑像素）。
#[derive(Clone)]
pub(super) struct Stripes {
    origin: (i32, i32),
    /// 各行画成几倍高。
    stretched: f64,
    width: i32,
    lines: Lines,
    end: f64,
}

impl Stripes {
    /// 画看得见的 `area` 里的那几条，`strength` 是露出来了几成。
    fn paint(&self, painter: &mut Painter, cx: &PaintCx<'_>, area: Rect, strength: f32) {
        let scale = f64::from(cx.px(1.0)) * self.stretched;
        let (left, top) = (cx.bounds.x + self.origin.0, cx.bounds.y + self.origin.1);
        let radius = cx.px(cx.theme.radius.row);
        let color = cx.theme.palette.state_layer(STRIPE * strength);
        let content = |y: i32| f64::from(y - top) / scale;
        let shown = content(area.y).max(0.0)..content(area.bottom());
        for (from, to) in self.lines.every_other_row(shown, self.end) {
            let y = |edge: f64| top + (edge * scale).round() as i32;
            let stripe = Rect::from_edges(left, y(from), left + self.width, y(to.min(self.end)));
            let radius = radius.min(stripe.height as f32 / 2.0);
            painter.fill_rounded_rect(stripe, radius, color);
        }
    }
}
