//! 文本查看器的纵向位置：位置是
//! 「视口顶上那一行的起点（字节偏移）+ 那一行里滚过的像素」，精度和文件多大无关。行高没量过的按一行估，量过的
//! 只增不减（换了行宽、字号时整个清掉重量）。估出来的只拿来估滑块多长、在哪；往上滚跨过的、拿来定底的行先真的量
//! （[`MeasureRow`]），不然等画到才发现折成了好几行，底就在更下面，往上滚时看着的字也会往下跳。
//!
//! 像素都是逻辑像素。

use std::collections::HashMap;

use crate::text_document::{TextJump, TextPreviewDocument, TextRow};

/// 排一行，说它真有多高。
pub(crate) type MeasureRow<'a> = dyn FnMut(&TextRow) -> f32 + 'a;

#[derive(Debug, Clone, Default)]
pub(crate) struct RowPosition {
    /// 视口顶上那一行的起点。
    pub(crate) anchor: u64,
    /// 那一行里已经滚过的像素。
    pub(crate) pixel: f32,
    /// 量过的行高，按行起点记。
    heights: HashMap<u64, f32>,
    /// 没换行时一行多高：没量过的行按它估。查看器每次排版先按字号量好它，再用这里别的方法。
    pub(crate) line_height: f32,
    /// 文字视口多高。
    pub(crate) viewport_height: f32,
}

/// 视口里的一行：窗口里第几行、顶边离视口顶多远、多高。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct VisibleRow {
    pub(crate) index: usize,
    pub(crate) y: f32,
    pub(crate) height: f32,
}

impl RowPosition {
    pub(crate) fn row_height(&self, start: u64) -> f32 {
        self.heights
            .get(&start)
            .copied()
            .unwrap_or(self.line_height)
    }

    /// 量到一行的真实高度（换行后好几行高）：只增不减，微差当没变。
    pub(crate) fn note_height(&mut self, start: u64, height: f32) {
        if height.is_finite() && height > self.row_height(start) + 0.01 {
            self.heights.insert(start, height);
        }
    }

    fn measured_height(&mut self, row: &TextRow, measure: &mut MeasureRow<'_>) -> f32 {
        self.note_height(row.start, measure(row));
        self.row_height(row.start)
    }

    /// 行宽、字号变了：量过的都不算了。
    pub(crate) fn forget_heights(&mut self) {
        self.heights.clear();
    }

    /// 顶上那一行滚过了几成。重排以后它高矮变了，照这个比例放回去，看着的字还在原处。
    pub(crate) fn passed(&self) -> f32 {
        // 还没量过一行多高时一定没滚过，不能拿零去除。
        if self.pixel > 0.0 {
            self.pixel / self.row_height(self.anchor)
        } else {
            0.0
        }
    }

    /// 只留还在窗口里的行的高度。
    pub(crate) fn keep_heights_within(&mut self, document: &TextPreviewDocument) {
        let rows = document.rows();
        let (first, last) = match (rows.front(), rows.back()) {
            (Some(first), Some(last)) => (first.start, last.end),
            _ => (0, 0),
        };
        self.heights
            .retain(|start, _| (first..last).contains(start));
    }

    pub(crate) fn anchor_index(&self, document: &TextPreviewDocument) -> Option<usize> {
        document.row_index(self.anchor).ok()
    }

    /// 顶上那一行不在窗口里了（窗口整个换了、两头被裁）：落到最近的一行。
    pub(crate) fn normalize(&mut self, document: &TextPreviewDocument) {
        let rows = document.rows();
        if rows.is_empty() {
            self.anchor = 0;
            self.pixel = 0.0;
            return;
        }
        if let Some(index) = document.row_index_containing(self.anchor) {
            if rows[index].start != self.anchor {
                self.anchor = rows[index].start;
                self.pixel = 0.0;
            }
            return;
        }
        let index = match document.row_index(self.anchor) {
            Ok(index) | Err(index) => index.min(rows.len() - 1),
        };
        self.anchor = rows[index].start;
        self.pixel = 0.0;
    }

    /// 从顶上那一行起看得见的行；第一行可以只露出一截。
    pub(crate) fn visible(&self, document: &TextPreviewDocument) -> Vec<VisibleRow> {
        let Some(mut index) = self.anchor_index(document) else {
            return Vec::new();
        };
        let rows = document.rows();
        let mut entries = Vec::new();
        let mut y = -self.pixel;
        while index < rows.len() && y < self.viewport_height {
            let height = self.row_height(rows[index].start);
            if y + height > 0.0 {
                entries.push(VisibleRow { index, y, height });
            }
            y += height;
            index += 1;
        }
        entries
    }

    /// 按像素滚：从顶上那一行一行一行走。走不出窗口（外面的还没读进来）；窗口到了文件尾时最后一行底边最多贴住
    /// 视口底边。返回真滚了多远（被夹住的不算）。
    pub(crate) fn scroll_by(
        &mut self,
        document: &TextPreviewDocument,
        delta: f32,
        measure: &mut MeasureRow<'_>,
    ) -> f32 {
        let rows = document.rows();
        let Some(mut index) = self.anchor_index(document) else {
            return 0.0;
        };
        let before = (self.anchor, self.pixel);
        let mut pixel = self.pixel + delta;
        while pixel > 0.0 && index + 1 < rows.len() {
            let height = self.row_height(rows[index].start);
            if pixel < height {
                break;
            }
            pixel -= height;
            index += 1;
        }
        while pixel < 0.0 && index > 0 {
            index -= 1;
            pixel += self.measured_height(&rows[index], measure);
        }
        let mut clamped = pixel.min(0.0);
        pixel = pixel.max(0.0);
        // 估出来的底只会比真的高：估着过了底，才值得把最后一屏排出来。
        if (index, pixel) > self.bottom(document) {
            self.measure_last_screen(document, measure);
        }
        let (last_index, last_pixel) = self.bottom(document);
        if (index, pixel) > (last_index, last_pixel) {
            let skipped: f32 = (last_index..index)
                .map(|row| self.row_height(rows[row].start))
                .sum();
            clamped = skipped + pixel - last_pixel;
            index = last_index;
            pixel = last_pixel;
        }
        self.anchor = rows[index].start;
        self.pixel = pixel;
        if (self.anchor, self.pixel) == before {
            return 0.0;
        }
        delta - clamped
    }

    fn measure_last_screen(
        &mut self,
        document: &TextPreviewDocument,
        measure: &mut MeasureRow<'_>,
    ) {
        let mut filled = 0.0;
        for row in document.rows().iter().rev() {
            if filled >= self.viewport_height {
                break;
            }
            filled += self.measured_height(row, measure);
        }
    }

    /// 能滚到的最远处：从窗口最后一行往上加行高，刚好填满视口。
    fn bottom(&self, document: &TextPreviewDocument) -> (usize, f32) {
        let rows = document.rows();
        let mut remaining = self.viewport_height;
        let mut index = rows.len();
        while index > 0 {
            let height = self.row_height(rows[index - 1].start);
            if height >= remaining {
                return (index - 1, height - remaining);
            }
            remaining -= height;
            index -= 1;
        }
        (0, 0.0)
    }

    /// 贴着文件末尾（追加的内容要跟着看）。
    pub(crate) fn at_bottom(&self, document: &TextPreviewDocument) -> bool {
        let Some(index) = self.anchor_index(document) else {
            return true;
        };
        let (last_index, last_pixel) = self.bottom(document);
        document.at_end() && (index, self.pixel + 0.5) >= (last_index, last_pixel)
    }
}

/// 滚动条：整个文件都读进来了按像素算（和普通滚动区一样），否则按字节比例——顶上那个字节在「文件长 − 一屏的字节」
/// 里占多少，到底正好是 1。拖到哪个比例就跳到哪个字节：不用知道一共多少行，也不受几亿像素时浮点精度的限制。
impl RowPosition {
    fn whole_file(document: &TextPreviewDocument) -> bool {
        document.at_start() && document.at_end()
    }

    fn window_height(&self, document: &TextPreviewDocument) -> f32 {
        document
            .rows()
            .iter()
            .map(|row| self.row_height(row.start))
            .sum()
    }

    /// 一屏的字节。
    fn viewport_bytes(&self, document: &TextPreviewDocument) -> u64 {
        let visible = self.visible(document);
        let rows = document.rows();
        match (visible.first(), visible.last()) {
            (Some(first), Some(last)) => rows[last.index].end - rows[first.index].start,
            _ => 0,
        }
    }

    /// 看得见的占全部多少（滑块多长）。
    pub(crate) fn share(&self, document: &TextPreviewDocument) -> f32 {
        let window = self.window_height(document);
        let total = if Self::whole_file(document) {
            window
        } else {
            (document.estimated_total_rows() as f32 * self.line_height).max(window)
        };
        if total <= 0.0 {
            1.0
        } else {
            (self.viewport_height / total).clamp(0.0, 1.0)
        }
    }

    /// 滚到了哪（0 到 1）。
    pub(crate) fn fraction(&self, document: &TextPreviewDocument) -> f32 {
        let Some(index) = self.anchor_index(document) else {
            return 0.0;
        };
        if self.at_bottom(document) && !(document.at_start() && index == 0 && self.pixel == 0.0) {
            return 1.0;
        }
        let rows = document.rows();
        if Self::whole_file(document) {
            let above: f32 = rows
                .iter()
                .take(index)
                .map(|row| self.row_height(row.start))
                .sum::<f32>()
                + self.pixel;
            let range = (self.window_height(document) - self.viewport_height).max(f32::EPSILON);
            return (above / range).clamp(0.0, 1.0);
        }
        let row = &rows[index];
        let within = f64::from(self.passed().clamp(0.0, 1.0));
        let top =
            (row.start - document.data_start()) as f64 + within * (row.end - row.start) as f64;
        let range = (document.len() - document.data_start())
            .saturating_sub(self.viewport_bytes(document))
            .max(1);
        (top / range as f64).clamp(0.0, 1.0) as f32
    }

    /// 拖滑块到 `fraction` 时该看文件里哪（按字节比例）。
    pub(crate) fn jump_to_fraction(
        &self,
        document: &TextPreviewDocument,
        fraction: f32,
    ) -> TextJump {
        if fraction <= 0.0 {
            TextJump::Start
        } else if fraction >= 1.0 {
            TextJump::End
        } else {
            let range = (document.len() - document.data_start())
                .saturating_sub(self.viewport_bytes(document)) as f64;
            TextJump::Offset(document.data_start() + (f64::from(fraction) * range) as u64)
        }
    }

    /// 拖滑块到 `fraction`：读进来的行里够得着就地滚过去（拖着时落点大多就在刚读进来的那些行里，不用每帧都让引擎
    /// 重读）；够不着交回要引擎跳到哪。
    pub(crate) fn scroll_to_fraction(
        &mut self,
        document: &TextPreviewDocument,
        fraction: f32,
        measure: &mut MeasureRow<'_>,
    ) -> Option<TextJump> {
        let rows = document.rows();
        let first = rows.front()?;
        if Self::whole_file(document) && fraction < 1.0 {
            self.anchor = first.start;
            self.pixel = 0.0;
            let range = (self.window_height(document) - self.viewport_height).max(0.0);
            self.scroll_by(document, fraction * range, measure);
            return None;
        }
        let jump = self.jump_to_fraction(document, fraction);
        let (anchor, lift) = match jump {
            TextJump::Start if document.at_start() => (first.start, 0.0),
            TextJump::End if document.at_end() => (self.anchor, f32::MAX / 4.0),
            TextJump::Offset(offset) => match document.row_index_containing(offset) {
                // 行里按字节比例落到对应的像素，拖着时位置是连着的。
                Some(index) if offset < rows[index].end => {
                    let row = &rows[index];
                    let within = (offset - row.start) as f32 / (row.end - row.start).max(1) as f32;
                    (row.start, within * self.row_height(row.start))
                }
                _ => return Some(jump),
            },
            _ => return Some(jump),
        };
        self.anchor = anchor;
        self.pixel = 0.0;
        self.scroll_by(document, lift, measure);
        None
    }
}

#[cfg(test)]
#[path = "row_position_tests.rs"]
mod tests;
