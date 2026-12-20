

use bennu_preview::window_shell::HEADER_BAR_HEIGHT;
use bennu_theme::metrics::CONTROL_HEIGHT;

/// 折两行时第二行下面留的空：和第一行在标准顶栏里上下各留的一样，两行间距也就是它。
pub(super) const SECOND_ROW_BOTTOM_GAP: f32 = (HEADER_BAR_HEIGHT - CONTROL_HEIGHT) / 2.0;

/// 主窗口内容顶栏（工具栏）画成 `rows` 行时的高度：第一行是标准顶栏高，往下每行多一行控件
/// 高 + 下边的空。窗格区起点、预览面板高度都按它算（经 `FileBrowser::main_toolbar_height`），
/// 和界面是同一个来源。
pub(crate) fn main_toolbar_height(rows: usize) -> f32 {
    HEADER_BAR_HEIGHT + rows.saturating_sub(1) as f32 * (CONTROL_HEIGHT + SECOND_ROW_BOTTOM_GAP)
}

