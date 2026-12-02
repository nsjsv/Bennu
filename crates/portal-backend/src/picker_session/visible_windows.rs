//! 此刻要排哪些行：列表、大图（按格子行）、多栏每一栏都只排视口上下多一段的行，其余用占位高度撑出总高
//! （主程序同规则，余量也相同）。列表在展开 / 收起动画进行中、或搜索结果里有摘要行时行高不一，按每行
//! 实际高度累加；平时行高相同，直接算。

use std::ops::Range;

use bennu_theme::column_geometry::{ColumnEntryGeometry, COLUMN_OVERSCAN_ROWS};
use bennu_theme::icon_grid_geometry::{
    row_count_for_entries, row_height, ICON_GRID_CONTENT_PADDING, ICON_GRID_OVERSCAN_ROWS,
};
use bennu_theme::list_rows::{LIST_OVERSCAN_ROWS, LIST_SNIPPET_LINE_HEIGHT};
use bennu_theme::virtual_range::{
    both_quiet, covered_offsets, initial_rows_for_height, initial_virtual_range,
    virtual_range_for_viewport, VirtualRange,
};

use super::columns::COLUMNS_SCALE;
use super::expansion::{LIST_HEADER_HEIGHT, LIST_ROW_HEIGHT};
use super::{PickerRow, PickerSession, SessionScrollRegion, ICON_GRID_EDGE};

/// 名字下面多一行正文摘要的行高。
const SNIPPET_ROW_HEIGHT: f32 = LIST_ROW_HEIGHT + LIST_SNIPPET_LINE_HEIGHT;
/// 视口还没量到（第一帧）时按这个高度排；滚动区第一次报告就会校正。
const FALLBACK_VIEWPORT_HEIGHT: f32 = 600.0;

impl PickerSession {
    /// 要排的行与上下占位高度（占位不含表头）。
    pub(crate) fn list_row_window(&self) -> VirtualRange {
        let total = self.rows.len();
        let Some(viewport) = self.scrollbar_viewport_for(&SessionScrollRegion::List) else {
            let rows = initial_rows_for_height(
                FALLBACK_VIEWPORT_HEIGHT,
                LIST_ROW_HEIGHT,
                LIST_OVERSCAN_ROWS,
            );
            return self.list_window_between(0, rows.min(total));
        };
        let offset = (viewport.offset_y - LIST_HEADER_HEIGHT).max(0.0);
        if self.list_rows_uniform() {
            return virtual_range_for_viewport(
                total,
                LIST_ROW_HEIGHT,
                offset,
                viewport.viewport_height,
                LIST_OVERSCAN_ROWS,
            );
        }
        let overscan = LIST_OVERSCAN_ROWS as f32 * LIST_ROW_HEIGHT;
        let rows = self.list_rows_between(
            offset - overscan,
            offset + viewport.viewport_height + overscan,
        );
        self.list_window_between(rows.start, rows.end)
    }

    /// 每行一样高（没在播展开动画、没有摘要行）：位置直接按行号乘。
    fn list_rows_uniform(&self) -> bool {
        !self.shows_search_snippets() && self.rows.iter().all(|row| row.height_progress >= 1.0)
    }

    /// 纵向 [low, high)（从第一行顶算）碰到的行。
    pub(super) fn list_rows_between(&self, low: f32, high: f32) -> Range<usize> {
        let total = self.rows.len();
        if self.list_rows_uniform() {
            let start = (low / LIST_ROW_HEIGHT).floor().max(0.0) as usize;
            let end = (high / LIST_ROW_HEIGHT).ceil().max(0.0) as usize;
            return start.min(total)..end.min(total);
        }
        let mut top = 0.0;
        let mut start = total;
        let mut end = total;
        for index in 0..total {
            let bottom = top + self.list_row_height(index);
            if start == total && bottom > low {
                start = index;
            }
            if top >= high {
                end = index;
                break;
            }
            top = bottom;
        }
        start.min(end)..end
    }

    /// 第 index 行的顶（从第一行顶算）。
    pub(super) fn list_row_top(&self, index: usize) -> f32 {
        if self.list_rows_uniform() {
            return index.min(self.rows.len()) as f32 * LIST_ROW_HEIGHT;
        }
        (0..index).map(|index| self.list_row_height(index)).sum()
    }

    /// 第 index 行此刻的高度（展开动画里按祖先进度缩）。
    pub(crate) fn list_row_height(&self, index: usize) -> f32 {
        self.rows.get(index).map_or(0.0, |row| {
            self.list_row_full_height(row) * row.height_progress.clamp(0.0, 1.0)
        })
    }

    /// 一行展开好以后的高度：搜索结果里有正文摘要的多一行摘要。
    pub(crate) fn list_row_full_height(&self, row: &PickerRow) -> f32 {
        let has_snippet = self
            .search_match(row.entry.path())
            .is_some_and(|found| found.snippet.is_some());
        if has_snippet {
            SNIPPET_ROW_HEIGHT
        } else {
            LIST_ROW_HEIGHT
        }
    }

    /// 最高的一行：翻页、缩略图余量按它算，不会跳过行。
    pub(super) fn tallest_list_row(&self) -> f32 {
        if self.shows_search_snippets() {
            SNIPPET_ROW_HEIGHT
        } else {
            LIST_ROW_HEIGHT
        }
    }

    fn list_window_between(&self, start: usize, end: usize) -> VirtualRange {
        let before = (0..start).map(|index| self.list_row_height(index)).sum();
        let after = (end..self.rows.len())
            .map(|index| self.list_row_height(index))
            .sum();
        VirtualRange {
            start,
            end,
            before_height: before,
            after_height: after,
        }
    }

    /// 交给 `report_scroll` 的安静范围：已排的行盖得住视口，且缩略图不用重排。
    pub(crate) fn list_scroll_quiet(&self, window: &VirtualRange) -> Range<f32> {
        if self.marquee_on(SessionScrollRegion::List) {
            return 0.0..0.0;
        }
        let Some(viewport) = self.scrollbar_viewport_for(&SessionScrollRegion::List) else {
            return 0.0..0.0;
        };
        let covered = covered_offsets(
            viewport.offset_y,
            LIST_OVERSCAN_ROWS as f32 * LIST_ROW_HEIGHT,
            window.before_height,
            window.after_height,
        );
        both_quiet(covered, self.scroll_quiet(SessionScrollRegion::List))
    }

    /// 大图要排的格子行（按行，不按格子）。
    pub(crate) fn icon_grid_row_window(&self) -> VirtualRange {
        let rows = row_count_for_entries(self.rows.len(), self.icon_grid_column_count().max(1));
        let height = row_height(ICON_GRID_EDGE);
        match self.scrollbar_viewport_for(&SessionScrollRegion::List) {
            Some(viewport) => virtual_range_for_viewport(
                rows,
                height,
                (viewport.offset_y - ICON_GRID_CONTENT_PADDING).max(0.0),
                viewport.viewport_height,
                ICON_GRID_OVERSCAN_ROWS,
            ),
            None => initial_virtual_range(
                rows,
                height,
                initial_rows_for_height(FALLBACK_VIEWPORT_HEIGHT, height, ICON_GRID_OVERSCAN_ROWS),
            ),
        }
    }

    pub(crate) fn icon_grid_scroll_quiet(&self, window: &VirtualRange) -> Range<f32> {
        self.covered_quiet(
            SessionScrollRegion::List,
            ICON_GRID_OVERSCAN_ROWS as f32 * row_height(ICON_GRID_EDGE),
            window,
        )
    }

    /// 多栏第 lane 栏要排的条目。
    pub(crate) fn lane_row_window(&self, lane: usize) -> VirtualRange {
        let geometry = ColumnEntryGeometry::for_scale(COLUMNS_SCALE);
        let total = self.column_entry_count(lane);
        match self.scrollbar_viewport_for(&SessionScrollRegion::ColumnsLane(lane)) {
            Some(viewport) => {
                let top = (viewport.offset_y - geometry.entries_top_padding).max(0.0);
                let bottom = (viewport.offset_y + viewport.viewport_height
                    - geometry.entries_top_padding)
                    .max(0.0);
                virtual_range_for_viewport(
                    total,
                    geometry.entry_scroll_height,
                    top,
                    bottom - top,
                    COLUMN_OVERSCAN_ROWS,
                )
            }
            None => initial_virtual_range(
                total,
                geometry.entry_scroll_height,
                initial_rows_for_height(
                    FALLBACK_VIEWPORT_HEIGHT,
                    geometry.entry_scroll_height,
                    COLUMN_OVERSCAN_ROWS,
                ),
            ),
        }
    }

    pub(crate) fn lane_scroll_quiet(&self, lane: usize, window: &VirtualRange) -> Range<f32> {
        self.covered_quiet(
            SessionScrollRegion::ColumnsLane(lane),
            COLUMN_OVERSCAN_ROWS as f32
                * ColumnEntryGeometry::for_scale(COLUMNS_SCALE).entry_scroll_height,
            window,
        )
    }

    fn covered_quiet(
        &self,
        region: SessionScrollRegion,
        overscan: f32,
        window: &VirtualRange,
    ) -> Range<f32> {
        // 框选中每次滚动都要知道：框的终点跟着指针下面的内容走。
        if self.marquee_on(region) {
            return 0.0..0.0;
        }
        let Some(viewport) = self.scrollbar_viewport_for(&region) else {
            return 0.0..0.0;
        };
        let covered = covered_offsets(
            viewport.offset_y,
            overscan,
            window.before_height,
            window.after_height,
        );
        both_quiet(covered, self.scroll_quiet(region))
    }
}

#[cfg(test)]
mod tests {
    use crate::picker_request::PickerKind;
    use crate::picker_session::scrollbar::ScrollbarViewport;
    use crate::picker_session::tests::{seeded_listing, session};
    use crate::picker_session::SessionScrollRegion;
    use file_core::entry::FileKind;

    use super::*;

    fn big_session(count: usize) -> PickerSession {
        let (mut session, _receiver) = session(PickerKind::OpenFile {
            multiple: false,
            directory: false,
        });
        let names: Vec<String> = (0..count).map(|index| format!("f{index:05}")).collect();
        let entries: Vec<(&str, FileKind)> = names
            .iter()
            .map(|name| (name.as_str(), FileKind::File))
            .collect();
        seeded_listing(&mut session, &entries);
        session
    }

    fn look_at(session: &mut PickerSession, offset_y: f32, height: f32) {
        session.scroll_viewports.insert(
            SessionScrollRegion::List,
            ScrollbarViewport {
                offset_x: 0.0,
                offset_y,
                viewport_width: 800.0,
                viewport_height: height,
                content_width: 800.0,
                content_height: LIST_HEADER_HEIGHT + session.rows().len() as f32 * LIST_ROW_HEIGHT,
            },
        );
    }

    #[test]
    fn only_rows_around_the_viewport_are_laid_out() {
        let mut session = big_session(10_000);
        look_at(
            &mut session,
            LIST_HEADER_HEIGHT + 5_000.0 * LIST_ROW_HEIGHT,
            600.0,
        );
        let window = session.list_row_window();
        let visible = (600.0 / LIST_ROW_HEIGHT).ceil() as usize;
        assert_eq!(window.start, 5_000 - LIST_OVERSCAN_ROWS);
        assert_eq!(window.end, 5_000 + visible + LIST_OVERSCAN_ROWS);
        let laid_out = (window.end - window.start) as f32 * LIST_ROW_HEIGHT;
        assert_eq!(
            window.before_height + laid_out + window.after_height,
            10_000.0 * LIST_ROW_HEIGHT
        );
    }

    #[test]
    fn the_first_frame_lays_out_a_window_height_of_rows() {
        let session = big_session(10_000);
        let window = session.list_row_window();
        assert_eq!(window.start, 0);
        assert!(window.end < 100);
        assert_eq!(
            window.end as f32 * LIST_ROW_HEIGHT + window.after_height,
            10_000.0 * LIST_ROW_HEIGHT
        );
    }

    #[test]
    fn rows_shrinking_in_an_animation_are_summed_by_their_real_height() {
        let mut session = big_session(200);
        for row in session.rows.iter_mut().take(100) {
            row.height_progress = 0.5;
        }
        // 前 100 行各半高 = 50 行高；视口从那里开始。
        look_at(
            &mut session,
            LIST_HEADER_HEIGHT + 50.0 * LIST_ROW_HEIGHT,
            280.0,
        );
        let window = session.list_row_window();
        assert!(window.start <= 100 && window.end > 110);
        let laid_out: f32 = (window.start..window.end)
            .map(|index| session.list_row_height(index))
            .sum();
        assert!(
            (window.before_height + laid_out + window.after_height - 150.0 * LIST_ROW_HEIGHT).abs()
                < 0.01
        );
    }

    #[test]
    fn the_grid_lays_out_only_rows_of_tiles_near_the_viewport() {
        use bennu_theme::icon_grid_geometry::{column_count_for_width, row_height};
        let mut session = big_session(10_000);
        session.select_view_mode(crate::picker_session::PickerViewMode::Icons);
        let columns = column_count_for_width(800.0, ICON_GRID_EDGE);
        let height = row_height(ICON_GRID_EDGE);
        look_at(
            &mut session,
            ICON_GRID_CONTENT_PADDING + 500.0 * height,
            600.0,
        );
        let window = session.icon_grid_row_window();
        assert_eq!(window.start, 500 - ICON_GRID_OVERSCAN_ROWS);
        assert!(window.end - window.start < 20);
        let total_rows = 10_000usize.div_ceil(columns);
        assert_eq!(
            window.before_height
                + (window.end - window.start) as f32 * height
                + window.after_height,
            total_rows as f32 * height
        );
    }

    #[test]
    fn a_lane_lays_out_only_entries_near_its_viewport() {
        let mut session = big_session(10_000);
        session.select_view_mode(crate::picker_session::PickerViewMode::Columns);
        let geometry = ColumnEntryGeometry::for_scale(COLUMNS_SCALE);
        session.scroll_viewports.insert(
            SessionScrollRegion::ColumnsLane(0),
            ScrollbarViewport {
                offset_x: 0.0,
                offset_y: geometry.entries_top_padding + 3_000.0 * geometry.entry_scroll_height,
                viewport_width: 240.0,
                viewport_height: 500.0,
                content_width: 240.0,
                content_height: 10_000.0 * geometry.entry_scroll_height,
            },
        );
        let window = session.lane_row_window(0);
        assert_eq!(window.start, 3_000 - COLUMN_OVERSCAN_ROWS);
        assert!(window.end - window.start < 60);
    }
}
