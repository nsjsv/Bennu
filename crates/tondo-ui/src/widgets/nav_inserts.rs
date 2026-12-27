//! 能插的那组（收藏）里的缝：拖着能插的东西停在两项中间、小标题、组下面的空白上时落在哪道缝上，那道线画在哪。

use tondo::DragOrigin;

use super::rows::RowKind;
use super::sizes::{CAPTION_HEIGHT, ROW_GAP, ROW_HEIGHT};
use super::{Nav, INSERT_EDGE};
use crate::widget::{Change, EventCx};

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 拖着 `origin` 拖来的东西停在 `y`（窗口坐标）时落在能插的那组的哪道缝上：项的上下边、小标题、组下面的空白
    /// 是缝，项的中间不是（放进那一项）；那组收着时插在最后。不在那组里、那组不要它是 `None`。
    pub(super) fn gap_at(&self, cx: &EventCx<'_, S>, y: f64, origin: DragOrigin) -> Option<usize> {
        let section = self
            .inserts
            .as_ref()
            .filter(|inserts| (inserts.takes)(cx.app(), origin))?
            .section;
        let y = self.inside(cx, y);
        // 一组到下一组的小标题为止，最后一组到底。
        let below = self
            .rows
            .iter()
            .find(|row| row.section == section + 1)
            .map_or(f32::INFINITY, |caption| caption.shown());
        if !(self.caption_top(section)..below).contains(&y) {
            return None;
        }
        let mut count = self.sections[section].tucked;
        for row in self.entry_rows(section) {
            let top = row.shown();
            if y < top + INSERT_EDGE {
                return Some(count);
            }
            if y < top + ROW_HEIGHT - INSERT_EDGE {
                return None;
            }
            count += 1;
        }
        Some(count)
    }

    /// 缝 `gap` 那道线的中线（逻辑像素，离导航顶）：两项中间、最后一项下面；组空着时在小标题下面。
    pub(super) fn gap_line(&self, gap: usize) -> f32 {
        let section = self.inserts.as_ref().expect("停在缝上才画线").section;
        if let Some(row) = self.entry_rows(section).nth(gap) {
            return row.shown() - ROW_GAP / 2.0;
        }
        self.entry_rows(section)
            .last()
            .map_or(self.caption_top(section) + CAPTION_HEIGHT, |row| {
                row.shown() + ROW_HEIGHT + ROW_GAP / 2.0
            })
    }

    fn caption_top(&self, section: usize) -> f32 {
        self.rows
            .iter()
            .find(|row| row.section == section && row.kind == RowKind::Caption)
            .expect("每组都有小标题那一行")
            .shown()
    }

    /// 停在了缝 `gap` 上（`None` 是不在缝上）：线挪过去、收起。
    pub(super) fn show_gap(&mut self, gap: Option<usize>, cx: &mut EventCx<'_, S>) {
        if self.gap != gap {
            self.gap = gap;
            cx.invalidate(Change::PAINT);
        }
    }
}
