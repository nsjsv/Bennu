//! 能套的那组（标签）里拖着一项：停在别的项中间是放到它下面，停在小标题上是回到最上层，停在同一层两项之间的缝上是换
//! 先后。别的项都不让位：一让，指针底下的那一项就跑了，放不进去。落在哪由一块强调色的底说：那一项整个亮起来，或者缝里
//! 一道线，在它们之间滑过去。

use std::rc::Rc;

use tondo::{Painter, Rect};

use super::super::appear::Appear;
use super::super::jelly::JellySpan;
use super::super::list::glow::paint_drop_target;
use super::super::press::quantize;
use super::rows::RowKind;
use super::sizes::{INSET, ROW_GAP, ROW_HEIGHT};
use super::{Nav, LINE};
use crate::widget::{EventCx, PaintCx};

/// 一项的上下边各这么宽算在缝里（逻辑像素）。
const EDGE: f32 = 8.0;

type Takes<S, T> = Rc<dyn Fn(&S, &T, Option<&T>) -> bool>;
type NestAction<S, T> = Rc<dyn Fn(&mut S, T, Option<T>)>;

/// 第 `section` 组的项能放到别的项下面。
pub(super) struct Nests<S, T> {
    section: usize,
    takes: Takes<S, T>,
    on_nest: NestAction<S, T>,
}

/// 松手会落在哪。
#[derive(Clone, PartialEq)]
pub(super) enum NestLanding {
    /// 第几行的下面。
    Under(usize),
    /// 最上层：停在小标题上（它是第几行）。
    TopLevel(usize),
    /// 换先后：各行从上到下的新先后，缝在离导航顶多远（逻辑像素）。
    Between { order: Vec<usize>, line: f32 },
}

/// 说落在哪的那一块。上下边按行高算。
pub(super) struct LandingMark {
    span: JellySpan,
    appear: Appear,
}

impl Default for LandingMark {
    fn default() -> Self {
        Self {
            span: JellySpan::new(0.0, 1.0),
            appear: Appear::hidden(),
        }
    }
}

impl LandingMark {
    pub(super) fn is_settled(&self) -> bool {
        self.span.is_settled() && self.appear.is_settled()
    }

    pub(super) fn step(&mut self, seconds: f64) {
        self.span.step(seconds);
        self.appear.step(seconds);
    }

    /// 看得出的样子，变了才重画。
    pub(super) fn look(&self) -> (i32, i32, i32) {
        let (top, bottom) = self.span.edges();
        let shown = f64::from(self.appear.look().opacity());
        (quantize(top), quantize(bottom), quantize(shown))
    }

    fn go(&mut self, band: Option<(f32, f32)>) {
        let Some((top, bottom)) = band else {
            self.appear.leave();
            return;
        };
        let rows = |edge: f32| f64::from(edge / ROW_HEIGHT);
        let (top, bottom) = (rows(top), rows(bottom));
        // 淡掉了的在新地方淡入，不从上次那里滑过来。
        match self.appear.look().opacity() == 0.0 {
            true => self.span.jump_to(top, bottom),
            false => self.span.move_to(top, bottom),
        }
        self.appear.come();
    }
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 刚加的这一组的项能拖到别的项上，放到它下面；拖到小标题上回到最上层（`None`）。`takes` 说拖着的这一项放不放得到
    /// 那里，松手交给 `on_nest`。
    pub fn nests(
        mut self,
        takes: impl Fn(&S, &T, Option<&T>) -> bool + 'static,
        on_nest: impl Fn(&mut S, T, Option<T>) + 'static,
    ) -> Self {
        let section = self.sections.len().checked_sub(1);
        self.nests = Some(Nests {
            section: section.expect("先加组，再说它能套"),
            takes: Rc::new(takes),
            on_nest: Rc::new(on_nest),
        });
        self
    }

    /// 第 `row` 行是能套的那组的一项。
    pub(super) fn nesting(&self, row: usize) -> bool {
        let section = self.rows[row].section;
        let nests = self
            .nests
            .as_ref()
            .is_some_and(|nests| nests.section == section);
        nests && self.entry(row).is_some()
    }

    /// 能套的那组的顶和底（逻辑像素）：拖着的一项只在这里面走。
    pub(super) fn nest_range(&self, row: usize) -> (f32, f32) {
        let section = self.rows[row].section;
        let (tops, _) = self.tops(&self.described());
        let mut own = (0..self.rows.len()).filter(|index| self.rows[*index].section == section);
        let first = own.next().expect("至少有它自己");
        (tops[first], tops[own.next_back().unwrap_or(first)])
    }

    /// 拖着第 `row` 行停在 `y`（逻辑像素，离导航顶）时会落在哪；放回原处、哪里都放不进是 `None`。
    pub(super) fn nest_landing(&self, app: &S, row: usize, y: f32) -> Option<NestLanding> {
        let nests = self.nests.as_ref().expect("能套才来问");
        let dragged = &self.entry(row).expect("拖着的是一项").value;
        let (tops, _) = self.tops(&self.described());
        let (block, siblings) = (self.block(row), self.siblings(row));
        let own = siblings.iter().position(|other| *other == block);
        let own = own.expect("自己在自己那一层里");
        let last = siblings.last().expect("至少有自己").end - 1;
        let seams = siblings.iter().map(|other| tops[other.start]);
        let seams = seams.chain([tops[last] + ROW_HEIGHT + ROW_GAP]);
        for (to, seam) in seams.enumerate() {
            let line = seam - ROW_GAP / 2.0;
            if (y - line).abs() > EDGE + ROW_GAP / 2.0 {
                continue;
            }
            // 自己上下那两道缝就是原处。
            if to == own || to == own + 1 {
                return None;
            }
            let to = if to > own { to - 1 } else { to };
            let order = self.order_with(&siblings, &block, to);
            return Some(NestLanding::Between { order, line });
        }
        let over = (0..self.rows.len()).find(|index| {
            let (top, height) = (tops[*index], self.rows[*index].height());
            (top..top + height).contains(&y)
        })?;
        if self.rows[over].section != nests.section || block.contains(&over) {
            return None;
        }
        match (self.rows[over].kind, self.entry(over)) {
            (_, Some(above)) => {
                (nests.takes)(app, dragged, Some(&above.value)).then_some(NestLanding::Under(over))
            }
            (RowKind::Caption, None) => {
                (nests.takes)(app, dragged, None).then_some(NestLanding::TopLevel(over))
            }
            (RowKind::Entry(_) | RowKind::Note | RowKind::Drawn, None) => None,
        }
    }

    /// 会落在 `landing`：那块底滑过去，哪里都不落就淡掉。
    pub(super) fn show_landing(&mut self, landing: Option<&NestLanding>) {
        let band = landing.map(|landing| match *landing {
            NestLanding::Under(row) | NestLanding::TopLevel(row) => {
                let (tops, _) = self.tops(&self.described());
                (tops[row], tops[row] + self.rows[row].height())
            }
            NestLanding::Between { line, .. } => (line - LINE / 2.0, line + LINE / 2.0),
        });
        self.landing_mark.go(band);
    }

    /// 松手，落在 `landing`。
    pub(super) fn nest(&self, row: usize, landing: NestLanding, cx: &mut EventCx<'_, S>) {
        let above = match landing {
            NestLanding::Between { order, .. } => return self.arranged(row, order, cx),
            NestLanding::Under(above) => self.entry(above).map(|entry| entry.value.clone()),
            NestLanding::TopLevel(_) => None,
        };
        let dragged = self.entry(row).expect("拖着的是一项").value.clone();
        let on_nest = Rc::clone(&self.nests.as_ref().expect("能套才落得下").on_nest);
        cx.update(move |app| on_nest(app, dragged, above));
    }

    pub(super) fn paint_landing(&self, painter: &mut Painter, cx: &PaintCx<'_>) {
        let shown = self.landing_mark.appear.look().opacity();
        if shown == 0.0 {
            return;
        }
        let (top, bottom) = self.landing_mark.span.edges();
        let edge = |rows: f64| cx.px(rows as f32 * ROW_HEIGHT).round() as i32;
        let (top, bottom) = (edge(top), edge(bottom));
        // 一道线两头和图标对齐，撑成一整行时到两边。
        let grown = (bottom - top) as f32 / cx.px(ROW_HEIGHT);
        let inset = (cx.px(INSET) * (1.0 - grown).clamp(0.0, 1.0)).round() as i32;
        let band = Rect::new(
            cx.bounds.x + inset,
            cx.bounds.y + top,
            cx.bounds.width - 2 * inset,
            bottom - top,
        );
        let radius = cx.px(cx.theme.radius.control).min(band.height as f32 / 2.0);
        paint_drop_target(painter, cx, band, radius, shown);
    }
}
