//! 能插的那组（收藏）里的缝：拖着能插的东西停在两项中间、小标题、组下面的空白上时落在哪道缝上，那道线画在哪。

use tondo::DragOrigin;

use super::{Nav, CAPTION_HEIGHT, INSERT_EDGE, ROW_GAP, ROW_HEIGHT};
use crate::widget::{Change, EventCx};

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 拖着 `origin` 拖来的东西停在 `y`（窗口坐标）时落在能插的那组的哪道缝上：项的上下边、小标题、组下面的空白
    /// 是缝，项的中间不是（放进那一项）；不在那组里、那组不要它是 `None`。
    pub(super) fn gap_at(&self, cx: &EventCx<'_, S>, y: f64, origin: DragOrigin) -> Option<usize> {
        let inserts = self
            .inserts
            .as_ref()
            .filter(|inserts| (inserts.takes)(cx.app(), origin))?;
        let y = (y - f64::from(cx.bounds().y)) as f32 / cx.scale();
        let super::Tops {
            captions,
            rows,
            height,
            ..
        } = self.tops();
        let end = captions.get(inserts.section + 1).copied().unwrap_or(height);
        if !(captions[inserts.section]..end).contains(&y) {
            return None;
        }
        let rows = &rows[self.rows_of(inserts.section)];
        for (index, top) in rows.iter().enumerate() {
            if y < top + INSERT_EDGE {
                return Some(index);
            }
            if y < top + ROW_HEIGHT - INSERT_EDGE {
                return None;
            }
        }
        Some(rows.len())
    }

    /// 缝 `gap` 那道线的中线（逻辑像素，离导航顶）：两项中间、最后一项下面；组空着时在小标题下面。
    pub(super) fn gap_line(&self, gap: usize) -> f32 {
        let section = self.inserts.as_ref().expect("停在缝上才画线").section;
        let super::Tops { captions, rows, .. } = self.tops();
        let rows = &rows[self.rows_of(section)];
        match rows.get(gap) {
            Some(top) => top - ROW_GAP / 2.0,
            None => rows
                .last()
                .map_or(captions[section] + CAPTION_HEIGHT, |top| {
                    top + ROW_HEIGHT + ROW_GAP / 2.0
                }),
        }
    }

    /// 停在了缝 `gap` 上（`None` 是不在缝上）：线挪过去、收起。
    pub(super) fn show_gap(&mut self, gap: Option<usize>, cx: &mut EventCx<'_, S>) {
        if self.gap != gap {
            self.gap = gap;
            cx.invalidate(Change::PAINT);
        }
    }
}
