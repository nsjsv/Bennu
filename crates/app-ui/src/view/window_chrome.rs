use iced::window;

use crate::app::FileBrowser;
use crate::model::{Message, WindowControlKind};

use bennu_preview::window_shell::{WindowShell, HEADER_BAR_HEIGHT};
use bennu_theme::metrics::CONTROL_HEIGHT;

/// 折两行时第二行下面留的空：和第一行在标准顶栏里上下各留的一样，两行间距也就是它。
pub(super) const SECOND_ROW_BOTTOM_GAP: f32 = (HEADER_BAR_HEIGHT - CONTROL_HEIGHT) / 2.0;

/// 主窗口内容顶栏（工具栏）画成 `rows` 行时的高度：第一行是标准顶栏高，往下每行多一行控件
/// 高 + 下边的空。窗格区起点、预览面板高度都按它算（经 `FileBrowser::main_toolbar_height`），
/// 和界面是同一个来源。
pub(crate) fn main_toolbar_height(rows: usize) -> f32 {
    HEADER_BAR_HEIGHT + rows.saturating_sub(1) as f32 * (CONTROL_HEIGHT + SECOND_ROW_BOTTOM_GAP)
}

/// 本进程窗口的外壳注入：窗口按钮与侧栏样式按用户设置，按钮发本进程的窗口管理消息，
/// 顶栏空白处可拖动、双击最大化。
pub(crate) fn window_shell(browser: &FileBrowser, window: window::Id) -> WindowShell<'_, Message> {
    let config = browser.user_config();
    WindowShell {
        config: &config.window_controls,
        sidebar_style: config.sidebar_style,
        window,
        frame_state: browser.window_frame_state(window),
        on_control: Box::new(host_window_control_message),
        title_drag: Message::WindowDragRequested(window),
        title_double_click: Message::WindowMaximizeToggled(window),
        on_resize: Box::new(move |direction| Message::WindowResizeRequested(window, direction)),
    }
}

fn host_window_control_message(kind: WindowControlKind, window: window::Id) -> Message {
    match kind {
        WindowControlKind::Minimize => Message::WindowMinimizeRequested(window),
        WindowControlKind::MaximizeRestore => Message::WindowMaximizeToggled(window),
        WindowControlKind::Close => Message::AuxiliaryWindowCloseRequested(window),
    }
}
