//! 图标网格几何的唯一共享实现：主软件（app-ui）与 portal 大图视图
//! 共用同一份常量与纯函数，禁止任何一侧复制副本。函数入参一律为
//! 原生类型（图标边长 u32、视口宽/偏移 f32），不依赖任何调用方的
//! 私有视口模型；依赖调用方视口结构体的换算留在各自 crate。

/// 基准图标边长：辅助几何按它同比例缩放（主软件默认档
/// DEFAULT_ICON_GRID_SIZE；portal 固定用这一档）。
const BASE_ICON_EDGE: u32 = 96;

const ICON_GRID_CONTENT_PADDING: f32 = 12.0;
const ICON_GRID_GAP: f32 = 12.0;
const ICON_GRID_TILE_EXTRA_WIDTH: f32 = 32.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconGridDirection {
    Up,
    Down,
    Left,
    Right,
}

// 图标边长是档位的唯一输入：卡片宽、间距按 96px 基准档同比例缩放。缩放结果一律取整到整数像素，
// 整行对齐的视口运算才精确。
fn scaled_by_icon_grid(base: f32, icon_edge: u32) -> f32 {
    (base * (icon_edge as f32 / BASE_ICON_EDGE as f32)).round()
}

fn grid_gap(icon_edge: u32) -> f32 {
    scaled_by_icon_grid(ICON_GRID_GAP, icon_edge)
}

fn tile_width(icon_edge: u32) -> f32 {
    icon_edge as f32 + scaled_by_icon_grid(ICON_GRID_TILE_EXTRA_WIDTH, icon_edge)
}

pub fn column_count_for_width(viewport_width: f32, icon_edge: u32) -> usize {
    let available_width = (viewport_width - ICON_GRID_CONTENT_PADDING * 2.0).max(0.0);
    let column_slot_width = tile_width(icon_edge) + grid_gap(icon_edge);
    ((available_width + grid_gap(icon_edge)) / column_slot_width)
        .floor()
        .max(1.0) as usize
}

pub fn thumbnail_edge(icon_edge: u32) -> u32 {
    icon_edge.saturating_mul(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_width_always_keeps_one_column() {
        assert_eq!(column_count_for_width(1.0, 96), 1);
    }

    #[test]
    fn column_count_changes_at_exact_slot_boundary() {
        let two_columns_width =
            ICON_GRID_CONTENT_PADDING * 2.0 + tile_width(96) * 2.0 + ICON_GRID_GAP;

        assert_eq!(column_count_for_width(two_columns_width - 0.1, 96), 1);
        assert_eq!(column_count_for_width(two_columns_width, 96), 2);
        assert_eq!(column_count_for_width(500.0, 96), 3);
    }

    #[test]
    fn thumbnail_request_uses_double_display_edge() {
        assert_eq!(thumbnail_edge(96), 192);
        assert_eq!(thumbnail_edge(192), 384);
    }
}
