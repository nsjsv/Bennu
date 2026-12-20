
use super::FileBrowser;

/// 终端字号。
pub(crate) const FONT_SIZE: f32 = 14.0;
/// 单元格宽度(像素):ASCII 按段整段排字,格子必须和所用等宽字体的 advance 一样宽,
/// 字才落在自己的格子里。
pub(crate) fn cell_width() -> f32 {
    FONT_SIZE * bennu_theme::font_families::monospace_advance_em()
}
/// 单元格高度(像素)。
pub(crate) const CELL_HEIGHT: f32 = FONT_SIZE * 1.4;
/// 展开面板顶部的分隔线 + 拖拽热区总高度。
const DRAG_HANDLE_HEIGHT: f32 = 6.0;
/// 终端标签条高度。
const TAB_STRIP_HEIGHT: f32 = 26.0;

/// 标签条可见性只由标签数量决定:≥2 个标签显示标签条,单标签只留右上角加号。
pub(crate) fn tab_strip_visible_for_tab_count(tab_count: usize) -> bool {
    tab_count >= 2
}

/// 标签条当前占据的高度;隐藏时为 0,这块高度让给终端画布。
fn tab_strip_height(tab_strip_visible: bool) -> f32 {
    if tab_strip_visible {
        TAB_STRIP_HEIGHT
    } else {
        0.0
    }
}

/// 面板高度中终端网格可用的部分:去掉拖拽手柄与标签条。
pub(crate) fn canvas_height_for_panel(height: f32, tab_strip_visible: bool) -> f32 {
    (height - DRAG_HANDLE_HEIGHT - tab_strip_height(tab_strip_visible)).max(CELL_HEIGHT)
}

/// 展开的终端占的高度（拖动线 + 标签条 + 画布）；收起时为 0。底部抽屉的高度由它和底部条
/// 一起算（`view::bottom_drawer_height`），和 [`terminal_panel`] 的分支是同一个判断。
pub(crate) fn terminal_panel_height(browser: &FileBrowser) -> f32 {
    if browser.terminal_panel.active_tab().is_some()
        && browser.terminal_panel.height() >= CELL_HEIGHT
    {
        let tab_strip_visible = browser.terminal_panel.tab_strip_visible();
        DRAG_HANDLE_HEIGHT
            + tab_strip_height(tab_strip_visible)
            + canvas_height_for_panel(browser.terminal_panel.height(), tab_strip_visible)
    } else {
        0.0
    }
}

