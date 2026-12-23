//! 网格里就地展开的文件夹（[`List::unfolded`]）垫的那一层底：满宽、圆角、比四周深一点，上边一个小尖指着文件夹；里面又展开
//! 的再垫一层，自然更深。底是列表自己画的，跟着内容滚。
//!
//! 展开、收起时底和里面的格子走一样远（[`super::motion`]）：底边从文件夹那一行下面拉下来，格子从底的上边里面滑出来，没出来
//! 的那一截裁掉（[`crate::widget::LayoutCx::cut`]），不和上面那一行的名字叠在一起。别的换法（换排序、列表换成网格）底就地
//! 淡出淡入。

use tondo::{Painter, Rect, Spring, SpringParams};

use super::glow::TILE_GAP;
use super::lines::{Band, LEAD, TRAIL};
use super::motion::{key_at, Arrangement, Fold, Rearrangement};
use super::List;
use crate::element::Key;
use crate::widget::{PaintCx, Widget};

/// 底的颜色多浓：正文色的淡色，悬停、选中盖在上面照样分得出。
const SHADE: f32 = 0.045;
/// 小尖多高（一半宽和它一样）、底的下边离下一行多远、每深一层左右各缩进多少（逻辑像素；最多到格子的底色边上，
/// [`super::glow::TILE_GAP`]）。
pub(super) const NOSE: f64 = 8.0;
const GAP: f64 = 6.0;
const INSET: f64 = 2.0;

/// 一条边从哪走到哪（内容里的高度，物理像素）。
#[derive(Clone, Copy)]
struct Edge {
    from: f64,
    to: f64,
}

/// 一层底。
struct Panel {
    /// 展开着的那个文件夹；外面那一层是谁的，画不到它外面。
    folder: Key,
    within: Option<Key>,
    /// 是现在的第几段（[`super::lines::Lines::bands`]）；收起了、还在推回去的没有。
    band: Option<usize>,
    /// 第几层，小尖的中线在哪（物理像素）。
    depth: usize,
    nose: f64,
    top: Edge,
    bottom: Edge,
    /// 该在的地方：在路上的可能只走到看得见的底边外面。
    aim: (f64, f64),
    progress: Spring,
    shown: Spring,
    /// 是展开、收起带着走的：格子从它的上边里面滑出来、滑进去。
    drawn: bool,
}

impl Panel {
    fn edges(&self) -> (f64, f64) {
        let progress = self.progress.value();
        let at = |edge: Edge| edge.from + (edge.to - edge.from) * progress;
        (at(self.top), at(self.bottom))
    }

    /// 从 `from` 走到 `to`。
    fn travel(&mut self, from: (f64, f64), to: (f64, f64)) {
        let edge = |from, to| Edge { from, to };
        (self.top, self.bottom) = (edge(from.0, to.0), edge(from.1, to.1));
        self.progress = Spring::new(0.0, SpringParams::REARRANGE);
        self.progress.set_target(1.0);
    }

    fn is_settled(&self) -> bool {
        self.progress.is_settled() && self.shown.is_settled()
    }

    fn step(&mut self, seconds: f64) {
        self.progress.step(seconds);
        self.shown.step(seconds);
    }
}

#[derive(Default)]
pub(super) struct Bands {
    /// 外面的在里面的前面。
    panels: Vec<Panel>,
}

impl Bands {
    /// 排好了各层底去哪，新的从哪来。`by` 是这一趟展开、收起走多远，`shift` 是原来的内容坐标换到现在的要挪多少（物理像素）。
    pub(super) fn arrange(
        &mut self,
        next: &Arrangement,
        moved: Rearrangement,
        (by, shift): (f64, f64),
    ) {
        let mut old = std::mem::take(&mut self.panels);
        let bands = next.lines.bands();
        let key = |band: &Band| key_at(next.order.as_ref(), band.strand.folder);
        for (index, band) in bands.iter().enumerate() {
            let aim = (band.top * next.unit, band.bottom * next.unit);
            // 停着的只要露出来的；在换位置的，走出去、走进来的都要。
            let in_view = aim.0 < next.view.1 && aim.1 > next.view.0;
            if moved == Rearrangement::Unchanged && !in_view {
                continue;
            }
            let folder = key(band);
            let known = old.iter().position(|panel| panel.folder == folder);
            let still = |at| Edge { from: at, to: at };
            let mut panel = known.map(|known| old.remove(known)).unwrap_or(Panel {
                folder,
                within: None,
                band: None,
                depth: 0,
                nose: 0.0,
                top: still(aim.0),
                bottom: still(aim.1),
                aim,
                progress: Spring::new(1.0, SpringParams::REARRANGE),
                shown: Spring::new(1.0, SpringParams::FADE),
                drawn: false,
            });
            let (top, bottom) = panel.edges();
            let was = known.map(|_| (top + shift, bottom + shift));
            if moved != Rearrangement::Unchanged {
                panel.drawn = matches!(moved, Rearrangement::Folded(_));
            }
            match moved {
                Rearrangement::Unchanged if panel.aim == aim => {}
                Rearrangement::Unchanged => {
                    (panel.top, panel.bottom) = (still(aim.0), still(aim.1));
                }
                Rearrangement::Arrived => panel.shown.jump_to(0.0),
                Rearrangement::Reordered | Rearrangement::Restyled => match was {
                    Some(was) => panel.travel(was, aim),
                    None => panel.shown.jump_to(0.0),
                },
                Rearrangement::Folded(fold) => {
                    let from = match was {
                        Some(was) => was,
                        // 拉开的那一段从没有到有；它里面本来就展开着的跟着一起滑出来。
                        None if fold.opened(&band.strand.slots) => (aim.0, aim.0),
                        None if fold.brings_in(band.strand.folder) => (aim.0 - by, aim.1 - by),
                        // 原来在看得见的底边外面。
                        None => (aim.0 + by, aim.1 + by),
                    };
                    // 在看得见的底边外面那一头，多远都只走这一趟这么远。
                    let from = (from.0.min(aim.0 + by), from.1.min(aim.1 + by));
                    let reached = |from: f64, to: f64| match to > next.view.1 {
                        true => to.min(from + by),
                        false => to,
                    };
                    panel.travel(from, (reached(from.0, aim.0), reached(from.1, aim.1)));
                }
            }
            let (_, _, column) = next.lines.place(band.strand.folder);
            panel.nose = (column as f64 + 0.5) * next.cell;
            panel.depth = next.lines.bands_around(band.strand.folder).count();
            panel.within = band.within.map(|outer| key(&bands[outer]));
            panel.band = Some(index);
            panel.aim = aim;
            panel.shown.set_target(1.0);
            self.panels.push(panel);
        }
        for mut panel in old {
            let shut_already = panel.band.take().is_none();
            let (top, bottom) = panel.edges();
            let (top, bottom) = (top + shift, bottom + shift);
            match moved {
                // 滚出去了的不要；推回去了、淡完了的拿掉。
                Rearrangement::Unchanged => {
                    if !shut_already || panel.is_settled() {
                        continue;
                    }
                }
                Rearrangement::Folded(_) if shut_already => panel.travel(
                    (top, bottom),
                    (panel.top.to + shift, panel.bottom.to + shift),
                ),
                Rearrangement::Folded(_) => {
                    let outer_stays = panel.within.is_none_or(|outer| {
                        self.panels
                            .iter()
                            .any(|kept| kept.band.is_some() && kept.folder == outer)
                    });
                    match outer_stays {
                        true => panel.travel((top, bottom.min(top + by)), (top, top)),
                        // 跟着外面那一段一起缩回去。
                        false => panel.travel((top, bottom), (top - by, bottom - by)),
                    }
                }
                Rearrangement::Reordered | Rearrangement::Restyled | Rearrangement::Arrived => {
                    panel.travel((top, bottom), (top, bottom));
                    panel.shown.retune(SpringParams::FADE_OUT);
                    panel.shown.set_target(0.0);
                }
            }
            self.panels.push(panel);
        }
    }

    pub(super) fn is_settled(&self) -> bool {
        self.panels.iter().all(Panel::is_settled)
    }

    /// 推一步，返回动没动。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let moving = !self.is_settled();
        for panel in &mut self.panels {
            panel.step(seconds);
        }
        moving
    }

    /// 第 `slot` 格从哪往上看不见（内容里的高度，物理像素）：它外面正在拉开、推回的各层底的上边，最低的那个。
    pub(super) fn mouth(&self, next: &Arrangement, slot: usize) -> Option<f64> {
        let drawn = |panel: &&Panel| panel.drawn && !panel.progress.is_settled();
        next.lines
            .bands_around(slot)
            .filter_map(|band| {
                let mut drawn = self.panels.iter().filter(drawn);
                drawn.find(|panel| panel.band == Some(band))
            })
            .map(|panel| panel.edges().0 + NOSE * next.unit)
            .reduce(f64::max)
    }
}

impl<S: 'static> List<S> {
    /// 刚拉开的那一段在看得见的底边外面的：滚到露出来（一屏放不下的，文件夹那一行顶到最上面）。`visible` 是看得见的高
    /// （物理像素）。文件夹自己不在眼前的（在别处等到读完了才拉开的）不动。
    pub(super) fn show_unfolded(&mut self, fold: Fold, visible: f64) {
        self.unfolding_to = None;
        let mut bands = self.lines.bands().iter();
        let Some(band) = bands.find(|band| fold.opened(&band.strand.slots)) else {
            return;
        };
        let scale = f64::from(self.scroller.scale());
        let (top, ..) = self.lines.place(band.strand.folder);
        if top * scale < self.scroller.pixel_offset() as f64 {
            return;
        }
        self.scroller
            .reveal(top, band.bottom.min(top + visible / scale));
        self.unfolding_to = Some(self.scroller.heading() * scale + visible);
    }

    /// 画各层底，在选中、悬停的底色和格子下面。
    pub(super) fn paint_bands(&self, painter: &mut Painter, cx: &PaintCx<'_>) {
        let area = self.scroll_area(cx.bounds);
        let origin = cx.bounds.y as f64 - self.scroller.pixel_offset() as f64;
        let px = |logical: f64| logical * f64::from(cx.px(1.0));
        let width = self.cell_pixels * self.lines.columns() as f64;
        let mut painted: Vec<(Key, Rect)> = Vec::with_capacity(self.bands.panels.len());
        for panel in &self.bands.panels {
            let (top, bottom) = panel.edges();
            let inset = px((INSET * panel.depth as f64).min(f64::from(TILE_GAP.0)));
            let rect = Rect::from_edges(
                cx.bounds.x + inset.round() as i32,
                (origin + top + px(NOSE)).round() as i32,
                cx.bounds.x + (width - inset).round() as i32,
                (origin + bottom - px(GAP)).round() as i32,
            );
            // 外面那一层滚出去了的没画，那就只按列表裁。
            let outer = painted
                .iter()
                .find(|(folder, _)| Some(*folder) == panel.within)
                .map_or(area, |(_, outer)| area.intersect(*outer));
            painted.push((panel.folder, rect));
            let shade = SHADE * panel.shown.value().clamp(0.0, 1.0) as f32;
            let color = cx.theme.palette.state_layer(shade);
            let painter = &mut painter.clipped(outer);
            if !rect.is_empty() {
                let radius = cx.px(cx.theme.radius.control).min(rect.height as f32 / 2.0);
                painter.fill_rounded_rect(rect, radius, color);
            }
            // 刚拉开时小尖跟着长出来。
            let grown = ((bottom - top) / px(LEAD + TRAIL)).clamp(0.0, 1.0);
            let height = (px(NOSE) * grown).round() as i32;
            let middle = cx.bounds.x as f32 + panel.nose as f32;
            for up in 0..height {
                let half = (height - up) as f32 - 0.5;
                let y = (rect.y - 1 - up) as f32;
                painter.fill_rounded_edges([middle - half, y, middle + half, y + 1.0], 0.0, color);
            }
        }
    }
}
