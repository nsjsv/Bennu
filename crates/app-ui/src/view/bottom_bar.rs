//! 底部抽屉：底部条（第二条可自定义的工具栏）在上，展开的终端在下。底部条终端展开时也在，
//! 夹在文件区和终端之间；它空着的地方就是抽屉的拉手，按住上下拖调终端高度。底部条一项都
//! 没有时不显示，终端用它自己那条拖动线。



use crate::app::FileBrowser;
use crate::toolbar::ToolbarBar;

/// 底部条一行的高度；顶上另有 1px 分隔线。放进来的地址栏、搜索框也是这一行高的紧凑样子
/// （`InputLook::BOTTOM`），不把这条撑高。
const BOTTOM_ROW_HEIGHT: f32 = 27.0;
const DIVIDER_LINE_HEIGHT: f32 = 1.0;

/// 底部条此刻的高度；一项都没有时为 0（不显示），编辑时空着也留出来好往里放。
fn bottom_bar_height(browser: &FileBrowser) -> f32 {
    let present = browser
        .user_config()
        .toolbars
        .items(ToolbarBar::Bottom)
        .iter()
        .any(|item| browser.toolbar_item_present(item));
    if !present && browser.toolbar_editing.is_none() {
        0.0
    } else {
        DIVIDER_LINE_HEIGHT + browser.bottom_toolbar_rows().len() as f32 * BOTTOM_ROW_HEIGHT
    }
}

/// 底部抽屉此刻的高度：悬浮面板安全区、右侧停靠区都按它让出底部，和画出来的是同一个来源。
pub(crate) fn bottom_drawer_height(browser: &FileBrowser) -> f32 {
    bottom_bar_height(browser) + crate::terminal_panel::view::terminal_panel_height(browser)
}

