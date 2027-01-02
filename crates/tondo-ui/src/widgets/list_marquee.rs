//! 拉框选：从空白处按下拖开，框住的条目选上（按着 Ctrl 或 Shift 时加在原来的上面）。框记在内容里，
//! 滚动时跟着内容走；拉到列表上下边附近自动滚，越往外越快。框住哪些按行列算，不用生成条目，10 万个
//! 也一样快。

use std::ops::Range;
use std::time::{Duration, Instant};

use tondo::Rect;

use super::cell::Strip;
use super::List;
use crate::element::{hash_key, Element};
use crate::selection::Selection;
use crate::tree::NodeId;
use crate::widget::{Change, EventCx, LayoutCx};
use crate::widgets::scroller::edge_speed;

pub(super) struct Marquee {
    /// 按下的地方在内容里的位置（物理像素，[`List::to_content`]）。
    origin: (f64, f64),
    /// 指针现在在哪（窗口坐标）。自动滚时指针不动，框跟着内容长。
    pointer: (f64, f64),
    /// 按下时就选着、要留下的（按着 Ctrl 或 Shift）；不按就是空的。
    base: Selection,
    /// 格子里排了东西的那块在格子里的位置（物理像素）：网格每格一样大，按看得见的一格量；框碰到
    /// 它才算框住，碰到格子之间的空白不算。
    content: Rect,
    /// 上次自动滚的时刻；没在滚是 `None`。
    scrolled_at: Option<Instant>,
}

impl<S: 'static> List<S> {
    /// 从空白处按下、挪开了：开始拉框。
    pub(super) fn start_marquee(
        &mut self,
        cx: &mut EventCx<'_, S>,
        at: (f64, f64),
        base: Selection,
    ) -> Marquee {
        let cell_size = Rect::new(
            0,
            0,
            self.cell_pixels.round() as i32,
            (self.row_height * self.scroller.scale()).round() as i32,
        );
        let content = self
            .items
            .clone()
            .next()
            .and_then(|index| self.cell_node(cx, index))
            .map_or(cell_size, |cell| {
                let (cell, content) = (
                    cx.tree.bounds(cell),
                    cx.tree.bounds(cx.tree.children(cell)[0]),
                );
                self.course.turn_rect(content.translate(-cell.x, -cell.y))
            });
        Marquee {
            origin: self.to_content(cx, at),
            pointer: at,
            base,
            content,
            scrolled_at: None,
        }
    }

    /// 指针动了：框跟到指针，重算框住的；到了边上开始自动滚。
    pub(super) fn drag_marquee(
        &mut self,
        marquee: &mut Marquee,
        cx: &mut EventCx<'_, S>,
        pointer: (f64, f64),
    ) {
        marquee.pointer = pointer;
        if marquee.scrolled_at.is_none() && self.scroll_speed(cx, pointer) != 0.0 {
            marquee.scrolled_at = Some(cx.now());
            cx.wake_after(Duration::ZERO);
        }
        self.reselect(marquee, cx);
    }

    /// 自动滚的一帧（每帧要一次 [`crate::widget::Event::Wake`]）：按过去的时间滚一段，框跟着长。
    pub(super) fn scroll_marquee(&mut self, marquee: &mut Marquee, cx: &mut EventCx<'_, S>) {
        let Some(last) = marquee.scrolled_at else {
            return;
        };
        let speed = self.scroll_speed(cx, marquee.pointer);
        if speed == 0.0 {
            marquee.scrolled_at = None;
            return;
        }
        let seconds = cx.now().saturating_duration_since(last).as_secs_f64();
        self.scroller.shift(speed * seconds);
        marquee.scrolled_at = Some(cx.now());
        cx.wake_after(Duration::ZERO);
        self.reselect(marquee, cx);
    }

    /// 松开：框收掉，选中的留着。
    pub(super) fn end_marquee(&mut self, cx: &mut EventCx<'_, S>) {
        self.band = None;
        cx.invalidate(Change::LAYOUT);
    }

    /// 指针在窗口里的 `at` 时每秒滚多少逻辑像素：往上是负的，不在边上是零。上边是列头下面。
    pub(super) fn scroll_speed(&self, cx: &EventCx<'_, S>, at: (f64, f64)) -> f64 {
        let (_, y) = self.in_list(cx.bounds(), at);
        let bounds = self.course.turn_rect(cx.bounds());
        edge_speed((self.pinned, bounds.height), y, cx.scale())
    }

    /// 按框现在盖住的重算选中，交给应用；框本身在下次排版时摆。
    fn reselect(&mut self, marquee: &Marquee, cx: &mut EventCx<'_, S>) {
        let pointer = self.to_content(cx, marquee.pointer);
        let band = (
            marquee.origin.0.min(pointer.0),
            marquee.origin.1.min(pointer.1),
            marquee.origin.0.max(pointer.0),
            marquee.origin.1.max(pointer.1),
        );
        self.band = Some(Rect::from_edges(
            band.0.round() as i32,
            band.1.round() as i32,
            band.2.round() as i32,
            band.3.round() as i32,
        ));
        cx.invalidate(Change::LAYOUT);
        let area = Selection::area(self.covered(band, marquee.content));
        let next = if marquee.base.is_empty() {
            area
        } else {
            marquee.base.union(&area)
        };
        self.select(cx, next);
    }

    /// 框占了看得见的（`visible` 这几行里的）哪几行：每行一条（组名那一行也算一行）。
    pub(super) fn band_rows(&self, visible: Range<usize>) -> Range<usize> {
        let Some(band) = self.band.filter(|band| !band.is_empty()) else {
            return 0..0;
        };
        let scale = f64::from(self.scroller.scale());
        let lines = self
            .lines
            .lines_between(f64::from(band.y) / scale, f64::from(band.bottom()) / scale);
        let (first, last) = (lines.start.max(visible.start), lines.end.min(visible.end));
        if first < last {
            first..last
        } else {
            0..0
        }
    }

    /// 第 `line` 行的上下边（物理像素，内容里）。
    fn line_pixels(&self, line: usize) -> (f64, f64) {
        let scale = f64::from(self.scroller.scale());
        let (top, bottom) = self.lines.line_span(line);
        (top * scale, bottom * scale)
    }

    /// 框在第 `line` 行上的那一条：框的上边、下边落在这一行就画上。
    pub(super) fn strip(&self, line: usize) -> Element<S> {
        let band = self.band.expect("有框才有条");
        let (top, bottom) = self.line_pixels(line);
        let mut element = Element::new(Strip {
            course: self.course,
            top: f64::from(band.y) >= top,
            bottom: f64::from(band.bottom()) <= bottom,
        });
        // 和条目的 key（下标或应用给的）分开：条目、框的条混在一串子控件里按 key 对上新旧。
        element.key = Some(hash_key(&("band", line)));
        element
    }

    /// 摆框的各条：每条是框在那一行里的一段，跟着内容滚（`origin` 见 [`List::place_pill`]）。
    pub(super) fn place_strips(
        &self,
        cx: &mut LayoutCx<'_, S>,
        nodes: &[NodeId],
        origin: (f64, f64),
    ) {
        let Some(band) = self.band else {
            return;
        };
        for (line, node) in self.strips.clone().zip(nodes) {
            let node = cx.update_child(*node, self.strip(line));
            let (top, bottom) = self.line_pixels(line);
            let top = top.max(f64::from(band.y)).round();
            let bottom = bottom.min(f64::from(band.bottom())).round();
            let at = (f64::from(band.x) + origin.0, top + origin.1);
            let size = (f64::from(band.width), bottom - top);
            self.course.seat(cx, node, at, size);
        }
    }

    /// 框（左、上、右、下，内容里的物理像素）碰到了哪些条目的内容：按组算，组里的格子一排排等距。
    fn covered(&self, band: (f64, f64, f64, f64), content: Rect) -> Vec<Range<usize>> {
        let scale = f64::from(self.scroller.scale());
        if self.shapes.is_some() {
            return self.covered_on_wall(band, content, scale);
        }
        let row = f64::from(self.row_height) * scale;
        let width = self.lines.columns();
        let Some(columns) = touched(
            band.0,
            band.2,
            self.cell_pixels,
            content.x,
            content.width,
            width,
        ) else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        for (top, first, count) in self.lines.spans_between(band.1 / scale, band.3 / scale) {
            let origin = top * scale;
            let rows = touched(
                band.1 - origin,
                band.3 - origin,
                row,
                content.y,
                content.height,
                count.div_ceil(width),
            );
            let Some(rows) = rows else {
                continue;
            };
            let end = first + count;
            let at = |line: usize, column: usize| (first + line * width + column).min(end);
            if columns == (0..width) {
                // 整行都框住了：连着的几行是一段。
                ranges.push(at(rows.start, 0)..at(rows.end, 0));
            } else {
                ranges.extend(rows.map(|line| at(line, columns.start)..at(line, columns.end)));
            }
        }
        ranges
    }

    /// 同 [`Self::covered`]，照片墙的一行行数：各项宽窄不一样，四边空的一样。
    fn covered_on_wall(
        &self,
        band: (f64, f64, f64, f64),
        content: Rect,
        scale: f64,
    ) -> Vec<Range<usize>> {
        let (beside, above) = (f64::from(content.x), f64::from(content.y));
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for line in self.lines.lines_between(band.1 / scale, band.3 / scale) {
            let (top, bottom) = self.line_pixels(line);
            if band.3 <= top + above || band.1 >= bottom - above {
                continue;
            }
            let mut touched = self.lines.line_items(line).filter(|item| {
                let slot = self.lines.slot(*item);
                band.0 < slot.right - beside && band.2 > slot.left + beside
            });
            let Some(first) = touched.next() else {
                continue;
            };
            let end = touched.next_back().unwrap_or(first) + 1;
            match ranges.last_mut() {
                // 上一行框到了最后一项，这一行从第一项起：是连着的一段。
                Some(last) if last.end == first => last.end = end,
                _ => ranges.push(first..end),
            }
        }
        ranges
    }
}

/// 一排等距的东西（第 `i` 个的内容从 `i * unit + start` 起、长 `length`）里，哪几个碰到了 `from..to`。
fn touched(
    from: f64,
    to: f64,
    unit: f64,
    start: i32,
    length: i32,
    count: usize,
) -> Option<Range<usize>> {
    if unit <= 0.0 || count == 0 {
        return None;
    }
    let (start, length) = (f64::from(start), f64::from(length));
    let first = ((from - start - length) / unit).floor() + 1.0;
    let last = ((to - start) / unit).ceil() - 1.0;
    let first = first.max(0.0) as usize;
    let last = last.min(count as f64 - 1.0);
    (last >= first as f64).then(|| first..last as usize + 1)
}

#[cfg(test)]
mod tests {
    use super::touched;

    #[test]
    fn only_items_whose_content_the_band_touches_count() {
        // 每格 100 宽，内容在格子里 10..90。
        assert_eq!(touched(0.0, 5.0, 100.0, 10, 80, 10), None, "只框住了空白");
        assert_eq!(touched(0.0, 11.0, 100.0, 10, 80, 10), Some(0..1));
        assert_eq!(
            touched(95.0, 205.0, 100.0, 10, 80, 10),
            Some(1..2),
            "两头都在空白里"
        );
        assert_eq!(touched(85.0, 215.0, 100.0, 10, 80, 10), Some(0..3));
        assert_eq!(
            touched(-50.0, 5000.0, 100.0, 10, 80, 10),
            Some(0..10),
            "夹在条目数里"
        );
    }
}
