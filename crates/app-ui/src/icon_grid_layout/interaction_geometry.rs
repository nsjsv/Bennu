//! 面板流段的几何遍历:可见条目收集(缩略图调度)、光标命中只认 Entry 格子;Band 透传子面板,
//! GroupHeader 是纯展示 chrome,不产生任何交互事实。键盘、reveal 走 `navigation`。

use std::path::Path;

use file_core::DirectoryEntry;

use super::{IconGridFlowSegment, IconGridPanelLayout};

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

