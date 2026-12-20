
use crate::config::ViewDensityLevel;

pub(crate) use bennu_theme::list_rows::{LIST_OVERSCAN_ROWS, LIST_ROW_HEIGHT};
/// 分组标题行的 chrome 高度:与表头总高同族(24 单元 + 8 内边距),
/// 属面板 chrome 不随密度缩放;行流构建与渲染共用本常量保证同口径。
pub(crate) const LIST_GROUP_HEADER_HEIGHT: f32 = 32.0;

mod columns;
mod search_rows;
pub(crate) use search_rows::list_snippet_line_height;

/// 列表条目几何在 100% 基础上按当前档位比例缩放；
/// 表头、列宽和面板外层留白不参与密度缩放。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ListGeometry {
    pub(crate) row_height: f32,
}

impl ListGeometry {
    pub(crate) fn for_level(level: ViewDensityLevel) -> Self {
        let scale = level.scale();
        // 缩放尺寸一律取整到整数像素：行高等整数几何让整行对齐的 viewport
        // 运算保持精确，虚拟范围、键盘揭示与缩略图调度不会各舍入到不同行。
        let scaled = |base: f32| (base * scale).round();
        let _row_padding_horizontal = scaled(LIST_ROW_PADDING[1] as f32);
        Self {
            row_height: scaled(LIST_ROW_HEIGHT),
        }
    }
}

pub(crate) fn list_initial_rows(window_height: f32, level: ViewDensityLevel) -> usize {
    bennu_theme::virtual_range::initial_rows_for_height(
        window_height - LIST_HEADER_HEIGHT,
        ListGeometry::for_level(level).row_height,
        LIST_OVERSCAN_ROWS,
    )
}
pub(crate) use bennu_theme::list_rows::LIST_HEADER_HEIGHT;
use bennu_theme::list_rows::LIST_ROW_PADDING;

#[cfg(test)]
#[path = "list_view/directory_status_tests.rs"]
mod directory_status_tests;

#[cfg(test)]
mod tests {
    use super::*;
    
    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    #[test]
    fn list_initial_rows_cover_full_window_without_scroll() {
        let default_level = crate::config::ViewDensityLevel::DEFAULT;
        let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().entries = (0..34)
            .map(|index| {
                DirectoryEntry::new(
                    std::path::PathBuf::from(format!("/workspace/item-{index:02}")),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                )
            })
            .collect();
        let range = crate::transfer_placeholder_view::list_row_layout(
            &browser,
            browser.pane_view(browser.active_pane_id()).unwrap(),
            LIST_ROW_HEIGHT,
        )
        .initial_range(list_initial_rows(900.0, default_level));
        assert_eq!(range.end, 34);

        let rows = list_initial_rows(900.0, default_level);
        assert!(rows as f32 * LIST_ROW_HEIGHT >= 900.0 - LIST_HEADER_HEIGHT);
    }

}
