//! 正文里选字：指针落在哪个字前面，按下、拖着时选到哪。

use crate::text_document::TextPosition;
use crate::text_preview_viewer::{ordered, word_range};

use super::State;

impl State {
    /// 非空选区的两头，按先后排好。
    pub(super) fn selected(&self) -> Option<(TextPosition, TextPosition)> {
        let (anchor, cursor) = self.anchor.zip(self.cursor)?;
        (anchor != cursor).then(|| ordered(anchor, cursor))
    }

    /// 正文区里 `(x, y)`（逻辑像素，x 已经加上横着滚过的）落在哪个字前面。在最后一行下面算最后一行行尾。
    pub(super) fn hit(&self, x: f32, y: f32) -> Option<TextPosition> {
        let mut last = None;
        for row in &self.rows {
            if y < row.y {
                break;
            }
            let height = self.position.row_height(row.start);
            if y < row.y + height {
                let column = row.paragraph.hit(x * self.scale, (y - row.y) * self.scale);
                return Some(TextPosition {
                    row: row.start,
                    column,
                });
            }
            last = Some(TextPosition {
                row: row.start,
                column: row.paragraph.text().len(),
            });
        }
        last
    }

    /// 连着点 `clicks` 下，`at`（[`Self::hit`] 给的）那里选的一段：一下是空的一段，两下是那个词，三下是那一行（超长行
    /// 切开的段各自算一行）。
    pub(super) fn around(&self, at: TextPosition, clicks: u8) -> (TextPosition, TextPosition) {
        let row = self.rows.iter().find(|row| row.start == at.row);
        let text = (row.expect("指针落在排着的一行里").paragraph).text();
        let (from, to) = match clicks {
            1 => (at.column, at.column),
            2 => word_range(text, at.column),
            _ => (0, text.len()),
        };
        let column = |column| TextPosition { column, ..at };
        (column(from), column(to))
    }

    /// 按着拖到 `at`：按下时选的那一段一直选着，点了几下就按字、按词、按行扩到那里。
    pub(super) fn stretch_to(&mut self, at: TextPosition) {
        let press = self.press.expect("按着才拖得动");
        let (from, to) = self.around(at, press.clicks);
        let (start, end) = press.origin;
        let (anchor, cursor) = match from < start {
            true => (end, from),
            false => (start, to.max(end)),
        };
        self.anchor = Some(anchor);
        self.cursor = Some(cursor);
    }
}
