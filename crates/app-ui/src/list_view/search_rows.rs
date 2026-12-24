//! 列表在搜索结果里多出来的东西：名字里搜到的字加粗、名字下面一行正文摘要、位置列。

use crate::config::ViewDensityLevel;
use bennu_theme::list_rows::LIST_SNIPPET_LINE_HEIGHT;

/// 搜索结果名字下面那行摘要的高度，随档位缩放；行流的几何与渲染共用。
pub(crate) fn list_snippet_line_height(level: ViewDensityLevel) -> f32 {
    (LIST_SNIPPET_LINE_HEIGHT * level.scale()).round()
}

#[cfg(test)]
mod tests {
    use super::{list_snippet_line_height};
    use crate::config::{
        ViewDensityLevel, ICON_GRID_SIZE_STEP, MAX_ICON_GRID_SIZE, MIN_ICON_GRID_SIZE,
    };
    use bennu_theme::typography::CAPTION_SIZE;

    #[test]
    fn snippet_line_holds_its_text_at_every_density() {
        for size in (MIN_ICON_GRID_SIZE..=MAX_ICON_GRID_SIZE).step_by(ICON_GRID_SIZE_STEP as usize)
        {
            let level = ViewDensityLevel::from_icon_grid_size(size);
            let text_size = (CAPTION_SIZE * level.scale()).round();
            assert!(list_snippet_line_height(level) >= text_size);
        }
    }
}
