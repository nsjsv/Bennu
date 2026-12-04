//! 面板流段的几何遍历:可见条目收集(缩略图调度)、光标命中只认 Entry 格子;Band 透传子面板,
//! GroupHeader 是纯展示 chrome,不产生任何交互事实。键盘、reveal 走 `navigation`。

use std::path::Path;

use file_core::DirectoryEntry;
use iced::Point;

use super::{IconGridFlowSegment, IconGridPanelLayout};
use crate::icon_grid_geometry::{
    grid_gap, row_height, tile_visual_height, tile_width, ICON_GRID_CONTENT_PADDING,
};

/// 单个交互条目的命中几何:键盘导航与 reveal 数学共用同一来源,
/// 保证落点与渲染一致。
#[derive(Debug, Clone, Copy)]
pub(super) struct IconGridEntryGeometry<'a> {
    /// 条目所在面板的目录；根面板显示的位置不是目录时没有。
    pub(super) directory: Option<&'a Path>,
    pub(super) entry: &'a DirectoryEntry,
    pub(super) center_x: f32,
    pub(super) center_y: f32,
    pub(super) top: f32,
    pub(super) bottom: f32,
}

pub(super) fn collect_visible_entries<'a>(
    panel: &IconGridPanelLayout<'a>,
    panel_top: f32,
    clip_bottom: f32,
    visible_top: f32,
    visible_bottom: f32,
    icon_edge: u32,
    collected: &mut Vec<super::IconGridVisibleEntry<'a>>,
) {
    for segment in &panel.flow {
        match segment {
            IconGridFlowSegment::Rows(rows) => {
                let Some(visible_rows) = rows.visible_rows_in_window(
                    panel_top,
                    clip_bottom,
                    visible_top,
                    visible_bottom,
                    icon_edge,
                ) else {
                    continue;
                };
                for row in visible_rows.start_row..visible_rows.end_row {
                    let start = row.saturating_mul(rows.column_count).min(rows.cell_count());
                    let end = start
                        .saturating_add(rows.column_count)
                        .min(rows.cell_count());
                    for index in start..end {
                        if let Some(entry) = rows.entry(index) {
                            collected.push(super::IconGridVisibleEntry { entry });
                        }
                    }
                }
            }
            IconGridFlowSegment::Band(band) if band.interactive => {
                let band_top = panel_top + band.top;
                let band_bottom = (band_top + band.height).min(clip_bottom);
                if band_top >= band_bottom
                    || band_top >= visible_bottom
                    || band_bottom <= visible_top
                {
                    continue;
                }
                collect_visible_entries(
                    &band.panel,
                    band_top,
                    band_bottom,
                    visible_top,
                    visible_bottom,
                    icon_edge,
                    collected,
                );
            }
            // 组头条没有条目可收集;折叠中/非交互 Band 不可见。
            IconGridFlowSegment::GroupHeader(_) | IconGridFlowSegment::Band(_) => {}
        }
    }
}

/// 光标落点(面板内容坐标)→ 交互条目:列位换算与
/// `collect_interactive_entries` 的命中几何同源(tile 宽 + 间隙的
/// 等宽槽位、行内顶端对齐),滚动后的 hover 补偿与 mouse_area 的
/// bounds 门控因此落在同一格子上。占位格、组头条、列间隙与 tile
/// 上下方的行内空白都不产生命中。
pub(super) fn find_interactive_entry_at_point<'a>(
    panel: &IconGridPanelLayout<'a>,
    panel_top: f32,
    panel_left: f32,
    icon_edge: u32,
    point: Point,
) -> Option<&'a DirectoryEntry> {
    for segment in &panel.flow {
        match segment {
            IconGridFlowSegment::Rows(rows) => {
                let rows_top = panel_top + rows.top;
                let local_y = point.y - rows_top;
                if local_y < 0.0 || local_y >= rows.height {
                    continue;
                }
                let local_row = (local_y / row_height(icon_edge)).floor().max(0.0) as usize;
                let row = rows.start_row + local_row;
                let slot = point.x - panel_left - ICON_GRID_CONTENT_PADDING;
                // 落在内容内边距左侧:整段无命中。
                if slot < 0.0 {
                    continue;
                }
                let column_slot = tile_width(icon_edge) + grid_gap(icon_edge);
                let column = (slot / column_slot) as usize;
                // 列间隙与最后一列之后的空白不命中;末行残缺的越界格子
                // 同样不命中。
                if column >= rows.column_count
                    || slot % column_slot >= tile_width(icon_edge)
                    || point.y
                        >= rows_top
                            + local_row as f32 * row_height(icon_edge)
                            + tile_visual_height(icon_edge)
                {
                    continue;
                }
                let cell_index = row.saturating_mul(rows.column_count) + column;
                if let Some(entry) = rows.entry(cell_index) {
                    return Some(entry);
                }
            }
            IconGridFlowSegment::Band(band) if band.interactive => {
                if let Some(found) = find_interactive_entry_at_point(
                    &band.panel,
                    panel_top + band.top,
                    panel_left,
                    icon_edge,
                    point,
                ) {
                    return Some(found);
                }
            }
            // 组头条不是格子,hover 补偿天然落空。
            IconGridFlowSegment::GroupHeader(_) | IconGridFlowSegment::Band(_) => {}
        }
    }
    None
}
