//! 鼠标框选（与主程序同）：在列表、大图、多栏一栏的空白处按下拖动画框，框到的条目被选中；按着 Ctrl
//! 开始的框加在原来的选中上。空白处只点一下 = 清掉选中（选文件夹时就是选当前文件夹）。
//!
//! 框的起点记在内容里（拖着时滚动，起点跟着内容走），指针记在可视区里；命中按行、格子的几何算
//! （行高、格子尺寸都是定值），不量控件。只有能多选的窗口画框。

use std::collections::HashSet;
use std::path::PathBuf;

use bennu_theme::column_geometry::{ColumnEntryGeometry, COLUMN_PADDING};
use bennu_theme::icon_grid_geometry::{
    grid_gap, row_height, tile_visual_height, tile_width, ICON_GRID_CONTENT_PADDING,
};

use super::columns::COLUMNS_SCALE;
use super::expansion::LIST_HEADER_HEIGHT;
use super::{PickerSession, PickerViewMode, SelectionGesture, SessionScrollRegion, ICON_GRID_EDGE};

/// 拖过这么远才算框选（与主程序 `POINTER_DRAG_ACTIVATION_DISTANCE` 同值），手抖不会把点击变成框选。
const MARQUEE_ACTIVATION_DISTANCE: f32 = 3.0;

/// 滚动区里的一点：相对可视区左上角（不含滚动偏移）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AreaPoint {
    pub(crate) x: f32,
    pub(crate) y: f32,
}

/// 内容里的矩形（含滚动偏移）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct ContentRect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl ContentRect {
    fn spanning(from: (f32, f32), to: (f32, f32)) -> Self {
        Self {
            left: from.0.min(to.0),
            top: from.1.min(to.1),
            right: from.0.max(to.0),
            bottom: from.1.max(to.1),
        }
    }

    fn crosses_rows(&self, top: f32, bottom: f32) -> bool {
        self.top < bottom && self.bottom > top
    }

    fn crosses(&self, left: f32, top: f32, right: f32, bottom: f32) -> bool {
        self.crosses_rows(top, bottom) && self.left < right && self.right > left
    }
}

#[derive(Debug)]
pub(crate) struct Marquee {
    region: SessionScrollRegion,
    /// 起点（内容坐标 = 按下处 + 那时的滚动偏移）。
    anchor: (f32, f32),
    pointer: AreaPoint,
    /// 拖过了启动距离：在画框。
    drawing: bool,
    /// 按着 Ctrl 开始时原来的选中（框到的加在上面）；否则是空的。
    kept: HashSet<PathBuf>,
}

impl PickerSession {
    /// 空白处按下：先按手势清选中（Ctrl 留着），多选窗口再开始框选。多栏按在哪栏就先把焦点给它。
    pub(super) fn marquee_pressed(
        &mut self,
        region: SessionScrollRegion,
        at: AreaPoint,
        gesture: SelectionGesture,
    ) {
        if let SessionScrollRegion::ColumnsLane(lane) = region {
            self.focus_lane(lane);
        }
        if gesture != SelectionGesture::Toggle {
            self.selection.clear();
        }
        self.marquee = None;
        if !self.selects_many() {
            return;
        }
        let (offset_x, offset_y) = self.scroll_offset(region);
        self.marquee = Some(Marquee {
            region,
            anchor: (at.x + offset_x, at.y + offset_y),
            pointer: at,
            drawing: false,
            kept: match gesture {
                SelectionGesture::Toggle => self.selection.paths().clone(),
                SelectionGesture::Replace | SelectionGesture::Extend => HashSet::new(),
            },
        });
    }

    pub(super) fn marquee_dragged(&mut self, region: SessionScrollRegion, at: AreaPoint) {
        let Some(marquee) = self
            .marquee
            .as_mut()
            .filter(|marquee| marquee.region == region)
        else {
            return;
        };
        marquee.pointer = at;
        self.apply_marquee();
    }

    pub(super) fn marquee_released(&mut self) {
        self.marquee = None;
    }

    /// 这块滚动区上正按着框选（还没拖开也算：一拖开就要知道滚了多少）。
    pub(crate) fn marquee_on(&self, region: SessionScrollRegion) -> bool {
        self.marquee
            .as_ref()
            .is_some_and(|marquee| marquee.region == region)
    }

    /// 这块滚动区滚了：框的终点跟着指针下面的内容变，重算框到的。
    pub(super) fn marquee_scrolled(&mut self, region: SessionScrollRegion) {
        if self
            .marquee
            .as_ref()
            .is_some_and(|marquee| marquee.region == region && marquee.drawing)
        {
            self.apply_marquee();
        }
    }

    /// 视图要画的框（区域坐标）：`(左, 上, 宽, 高)`；没在画就是 `None`。
    pub(crate) fn marquee_rectangle(&self, region: SessionScrollRegion) -> Option<[f32; 4]> {
        let marquee = self
            .marquee
            .as_ref()
            .filter(|marquee| marquee.region == region && marquee.drawing)?;
        let (offset_x, offset_y) = self.scroll_offset(region);
        let anchor = (marquee.anchor.0 - offset_x, marquee.anchor.1 - offset_y);
        let left = anchor.0.min(marquee.pointer.x);
        let top = anchor.1.min(marquee.pointer.y);
        Some([
            left,
            top,
            (anchor.0 - marquee.pointer.x).abs().max(1.0),
            (anchor.1 - marquee.pointer.y).abs().max(1.0),
        ])
    }

    fn scroll_offset(&self, region: SessionScrollRegion) -> (f32, f32) {
        self.scrollbar_viewport_for(&region)
            .map_or((0.0, 0.0), |viewport| {
                (viewport.offset_x, viewport.offset_y)
            })
    }

    /// 按框重算选中集：原来留着的 ∪ 框到的能选的条目；光标、锚点落在框到的最后一个上。
    fn apply_marquee(&mut self) {
        let Some(marquee) = self.marquee.as_ref() else {
            return;
        };
        let (offset_x, offset_y) = self.scroll_offset(marquee.region);
        let pointer = (marquee.pointer.x + offset_x, marquee.pointer.y + offset_y);
        let moved = (pointer.0 - marquee.anchor.0).hypot(pointer.1 - marquee.anchor.1);
        let drawing = marquee.drawing || moved >= MARQUEE_ACTIVATION_DISTANCE;
        if !drawing {
            return;
        }
        let rect = ContentRect::spanning(marquee.anchor, pointer);
        let region = marquee.region;
        let mut selected = marquee.kept.clone();
        let hits = self.marquee_hits(region, rect);
        let last = hits.last().cloned();
        selected.extend(hits);
        if let Some(marquee) = self.marquee.as_mut() {
            marquee.drawing = true;
        }
        self.selection.set(selected, last.clone());
        if let Some(last) = last {
            self.keyboard_nav.place_cursor(&last);
        }
    }

    /// 框到的能选的条目，按显示顺序。
    fn marquee_hits(&self, region: SessionScrollRegion, rect: ContentRect) -> Vec<PathBuf> {
        let hit_entries: Vec<&file_core::DirectoryEntry> = match (region, self.view_mode()) {
            (SessionScrollRegion::List, PickerViewMode::List) => {
                let mut top = LIST_HEADER_HEIGHT;
                let mut hits = Vec::new();
                for (index, row) in self.rows.iter().enumerate() {
                    let bottom = top + self.list_row_height(index);
                    if rect.crosses_rows(top, bottom) {
                        hits.push(&row.entry);
                    }
                    top = bottom;
                }
                hits
            }
            (SessionScrollRegion::List, PickerViewMode::Icons) => {
                let columns = self.icon_grid_column_count().max(1);
                let tile = tile_width(ICON_GRID_EDGE);
                let stride_x = tile + grid_gap(ICON_GRID_EDGE);
                let stride_y = row_height(ICON_GRID_EDGE);
                let tile_height = tile_visual_height(ICON_GRID_EDGE);
                self.rows
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| {
                        let left = ICON_GRID_CONTENT_PADDING + (index % columns) as f32 * stride_x;
                        let top = ICON_GRID_CONTENT_PADDING + (index / columns) as f32 * stride_y;
                        rect.crosses(left, top, left + tile, top + tile_height)
                    })
                    .map(|(_, row)| &row.entry)
                    .collect()
            }
            (SessionScrollRegion::ColumnsLane(lane), PickerViewMode::Columns) => {
                let geometry = ColumnEntryGeometry::for_scale(COLUMNS_SCALE);
                let first_top = f32::from(COLUMN_PADDING[0]);
                self.column_entries_iter(lane)
                    .enumerate()
                    .filter(|(index, _)| {
                        let top = first_top + *index as f32 * geometry.entry_scroll_height;
                        rect.crosses_rows(top, top + geometry.entry_height)
                    })
                    .map(|(_, entry)| entry)
                    .collect()
            }
            _ => Vec::new(),
        };
        hit_entries
            .into_iter()
            .filter(|entry| self.entry_selectable(entry))
            .map(|entry| entry.path().to_path_buf())
            .collect()
    }
}
