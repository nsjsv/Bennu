//! 键盘路由：全局按键 → 会话消息的裁决层。优先级（对齐主软件
//! keyboard-routing 规范的 captured 语义）：
//! 1. 补全面板活跃：↑/↓/Tab/Shift+Tab 无视 captured 优先归补全；
//! 2. Esc：编辑态退编辑 > type-ahead 清缓冲 > 未捕获时关窗（预览窗同样只在未捕获时关：
//!    被捕获的 Esc 是查看器在关菜单、搜索条或取消选区）；
//! 3. 仅 Ignored 的动作：Ctrl+A 全选、Enter、Backspace 上级、列表
//!    导航与 type-ahead 字符（编辑态的 Enter/字符已被 text_input 捕获，
//!    天然不进这里）。
//!
//! 从 main.rs 拆出以守住其行数上限；路由判定独立成纯函数便于单测。

use iced::{keyboard, window, Task};

use bennu_theme::icon_grid_geometry::IconGridDirection;

use super::{Message, PickerDaemon};
use crate::picker_session::{
    PathSuggestionDirection, PickerSession, SelectionGesture, SessionMessage,
};

pub(crate) fn handle_key(
    daemon: &PickerDaemon,
    window_id: window::Id,
    key: keyboard::Key,
    modifiers: keyboard::Modifiers,
    captured: bool,
) -> Task<Message> {
    if matches!(key, keyboard::Key::Named(keyboard::key::Named::Space)) {
        // Space 预览（主软件 ShortcutAction::Preview / 预览窗内
        // CapturedPreviewShortcutPressed 的合流）。
        if let Some(source) = space_toggle_source(daemon, window_id, captured) {
            if daemon.preview.is_preview_window(window_id) {
                // 预览窗里的 Space 可能是在文本预览的搜索条里打字：先查真实焦点。
                return bennu_preview::task::into_iced(
                    bennu_preview::text_find_bar::unless_find_input_focused(
                        Message::PreviewSpacePressed { source },
                    ),
                );
            }
            return dispatch_space_toggle(source);
        }
        return Task::none();
    }
    if daemon.preview.is_preview_window(window_id) {
        // 视频全屏时 Esc 只退出全屏，不关预览。
        if daemon.preview.engine.video_fullscreen.is_some()
            && matches!(key, keyboard::Key::Named(keyboard::key::Named::Escape))
        {
            return Task::done(Message::Preview(
                bennu_preview::preview_message::PreviewMessage::VideoFullscreenToggled,
            ));
        }
        // 未捕获的 Esc 关预览（与主软件辅助窗口一致：被捕获的 Esc 只「离开」）；
        // 其余键归预览窗控件（滚动/媒体控件由 iced widget 自理）。
        if preview_escape_requested(daemon, window_id, &key, captured) {
            return dispatch_preview_close();
        }
        return Task::none();
    }
    let Some(session) = daemon.windows.get(&window_id) else {
        return Task::none();
    };
    match key_message(session, &key, modifiers, captured) {
        Some(message) => dispatch_session_message(window_id, message),
        None => Task::none(),
    }
}

/// Space 预览裁决（纯函数便于单测）：Some(source) = 触发 toggle，
/// source = 选中项所属选择窗（预览窗内按下时为发起会话的请求窗，
/// 可能已亡 → None → toggle 退化为关闭）；外层 None = 不触发。
/// 选择窗内仅未捕获且非编辑态触发（Space 是 Named 键，不与仅认
/// Character 的 type-ahead 竞争）；预览窗内 captured 与否同语义。
fn space_toggle_source(
    daemon: &PickerDaemon,
    window_id: window::Id,
    captured: bool,
) -> Option<Option<window::Id>> {
    if daemon.preview.is_preview_window(window_id) {
        return Some(daemon.preview.selection_source_window(window_id));
    }
    let editing = daemon
        .windows
        .get(&window_id)
        .is_some_and(|session| session.address_editing().is_some());
    (!captured && !editing).then_some(Some(window_id))
}

fn dispatch_space_toggle(source: Option<window::Id>) -> Task<Message> {
    Task::perform(async {}, move |_| Message::PreviewSpacePressed { source })
}

/// Esc 分层门禁（纯函数便于单测）：预览窗里没被控件捕获的 Esc 关预览；
/// 其余键与选择窗的 Esc 均不走此路（选择窗 Esc 走既有会话裁决：编辑退
/// 编辑 > type-ahead > 关窗），互不穿透。
fn preview_escape_requested(
    daemon: &PickerDaemon,
    window_id: window::Id,
    key: &keyboard::Key,
    captured: bool,
) -> bool {
    daemon.preview.is_preview_window(window_id)
        && !captured
        && matches!(key, keyboard::Key::Named(keyboard::key::Named::Escape))
}

/// 预览窗 Esc：只关预览（焦点回请求窗在关闭路径内）。
fn dispatch_preview_close() -> Task<Message> {
    Task::perform(async {}, |_| Message::PreviewCloseFocused)
}

/// 键位 → 会话消息的完整裁决（纯函数，优先级见模块文档）。
fn key_message(
    session: &PickerSession,
    key: &keyboard::Key,
    modifiers: keyboard::Modifiers,
    captured: bool,
) -> Option<SessionMessage> {
    // 补全面板的方向键/Tab 优先于一切：text_input 聚焦会捕获这些键
    //（captured=true），必须在此消费而不是等 Ignored——与主软件在
    // 全局 handler 先查 address_suggestion_keyboard_is_active 同构。
    if session.address_suggestion_keyboard_is_active() {
        if let Some(message) = address_suggestion_key_message(key, modifiers) {
            return Some(message);
        }
    }
    if matches!(key, keyboard::Key::Named(keyboard::key::Named::Escape)) {
        return escape_message(session, captured);
    }
    // 其余全局动作（Enter 确认、Ctrl+A 全选、列表导航、type-ahead）只认
    // Ignored：text_input 已用 Enter 提交草稿、用 Ctrl+A 选中文本、用
    // 字符键打字，重复触发会互相打架。
    if captured {
        return None;
    }
    if let Some(message) = shortcut_message(key, modifiers) {
        return Some(message);
    }
    if let keyboard::Key::Character(character) = key {
        if modifiers.control() && character.eq_ignore_ascii_case("a") {
            return Some(SessionMessage::SelectAllPressed);
        }
        // 与主程序同键。
        if modifiers.control() && !modifiers.shift() && character.eq_ignore_ascii_case("h") {
            return Some(SessionMessage::HiddenFilesToggled);
        }
        if modifiers.control() && modifiers.shift() && character.eq_ignore_ascii_case("n") {
            return Some(SessionMessage::NewFolderStarted);
        }
        // 粘贴截图、复制来的文件（输入框里的 Ctrl+V 被输入框接走，到不了这里）。
        if modifiers.control() && !modifiers.shift() && character.eq_ignore_ascii_case("v") {
            return Some(SessionMessage::PasteRequested);
        }
    }
    // 打 `/`、`~`（type-ahead 没在打字时）= 开始输路径，与 GTK 同；打字途中的 `/`、`~` 照旧是找名字。
    if let keyboard::Key::Character(character) = key {
        if (character.as_str() == "/" || character.as_str() == "~")
            && list_key_modifiers_clear(modifiers)
            && !session.type_ahead_is_active()
        {
            return Some(SessionMessage::AddressEditingStartedWith {
                text: character.to_string(),
            });
        }
    }
    list_navigation_message(session, key, modifiers)
}

/// 与主程序同键的导航快捷键：Ctrl+L 编辑地址，Alt+← / → / ↑ 后退、前进、上级，Alt+Home 回家，F5 刷新。
fn shortcut_message(key: &keyboard::Key, modifiers: keyboard::Modifiers) -> Option<SessionMessage> {
    use keyboard::key::Named;
    let only_alt = modifiers.alt() && !modifiers.control() && !modifiers.shift();
    match key.as_ref() {
        keyboard::Key::Character(character)
            if modifiers.control()
                && !modifiers.shift()
                && !modifiers.alt()
                && character.eq_ignore_ascii_case("l") =>
        {
            Some(SessionMessage::AddressEditingStarted)
        }
        keyboard::Key::Character(character)
            if modifiers.control()
                && !modifiers.shift()
                && !modifiers.alt()
                && character.eq_ignore_ascii_case("f") =>
        {
            Some(SessionMessage::SearchFocusRequested)
        }
        keyboard::Key::Named(Named::ArrowLeft) if only_alt => Some(SessionMessage::NavigateBack),
        keyboard::Key::Named(Named::ArrowRight) if only_alt => {
            Some(SessionMessage::NavigateForward)
        }
        keyboard::Key::Named(Named::ArrowUp) if only_alt => Some(SessionMessage::NavigateUp),
        keyboard::Key::Named(Named::Home) if only_alt => Some(SessionMessage::NavigateHome),
        keyboard::Key::Named(Named::F5) if !modifiers.control() && !modifiers.alt() => {
            Some(SessionMessage::RefreshPressed)
        }
        _ => None,
    }
}

/// Esc 优先级：编辑态退编辑（无视 captured）> type-ahead 清缓冲 > 未
/// 捕获时关窗。缓冲对用户不可见，直接关窗会丢掉"取消跳转"的意图。
fn escape_message(session: &PickerSession, captured: bool) -> Option<SessionMessage> {
    // 解锁表单的密码框总是有焦点（captured），Esc 先收表单。
    if session.sidebar().unlock.is_some() {
        return Some(SessionMessage::UnlockCancelled);
    }
    // 新建文件夹的起名框同理：Esc 只收起它。
    if session.new_folder_draft().is_some() {
        return Some(SessionMessage::NewFolderCancelled);
    }
    // 右键菜单、改名小框：Esc 只收起它们。
    if session.rename_draft().is_some() {
        return Some(SessionMessage::RenameCancelled);
    }
    if session.context_menu().is_some() {
        return Some(SessionMessage::ContextMenuDismissed);
    }
    if session.address_editing().is_some() {
        return Some(SessionMessage::AddressEditingCancelled);
    }
    // 在搜索里（或搜索框里还有字）：先清掉搜索、回到原文件夹，不关窗。
    if session.location().search().is_some() || !session.search_input().is_empty() {
        return Some(SessionMessage::SearchCleared);
    }
    if session.type_ahead_is_active() {
        return Some(SessionMessage::TypeAheadReset);
    }
    if !captured {
        return Some(SessionMessage::DismissPressed);
    }
    None
}

/// 非编辑态列表键映射：Enter/Backspace/Home/End/PageUp/PageDown/
/// ↑↓←→ 与无 ctrl/alt/command 修饰的字符键（type-ahead）。←/→ 与
/// Enter 需要光标行的种类与模式判定，查询方法在 keyboard_nav 子模块。
fn list_navigation_message(
    session: &PickerSession,
    key: &keyboard::Key,
    modifiers: keyboard::Modifiers,
) -> Option<SessionMessage> {
    use keyboard::key::Named;
    if !list_key_modifiers_clear(modifiers) {
        return None;
    }
    // Shift + 移动键 = 从锚点扩选到落点（文件管理器通例）。
    let gesture = if modifiers.shift() {
        SelectionGesture::Extend
    } else {
        SelectionGesture::Replace
    };
    match key {
        keyboard::Key::Named(Named::Enter) => {
            // 光标在目录行（非选目录模式）→ 复用双击激活（列表进入目
            // 录；多栏打开子栏）；其余 → 确认（多选保持选中集）。
            Some(match session.keyboard_enter_activation() {
                Some(activation) => activation,
                None => SessionMessage::ConfirmPressed,
            })
        }
        keyboard::Key::Named(Named::Backspace) => Some(SessionMessage::NavigateUp),
        // 方向键位移随视图模式变化（列表 ±1 行；大图上下跨列数、
        // 左右 ±1），唯一实现见 view_mode::cursor_move_delta。
        keyboard::Key::Named(Named::ArrowUp) => {
            cursor_move_message(session, IconGridDirection::Up, gesture)
        }
        keyboard::Key::Named(Named::ArrowDown) => {
            cursor_move_message(session, IconGridDirection::Down, gesture)
        }
        // 列表：仅目录行劫持折叠/展开开关，文件行透传；大图：光标
        // 左右移动；多栏：父子栏之间的焦点移动（← 回父栏、→ 进入
        // 选中目录）。
        keyboard::Key::Named(Named::ArrowLeft) => {
            cursor_move_message(session, IconGridDirection::Left, gesture)
        }
        keyboard::Key::Named(Named::ArrowRight) => {
            cursor_move_message(session, IconGridDirection::Right, gesture)
        }
        keyboard::Key::Named(Named::Home) => Some(SessionMessage::ListCursorJumped {
            to_end: false,
            gesture,
        }),
        keyboard::Key::Named(Named::End) => Some(SessionMessage::ListCursorJumped {
            to_end: true,
            gesture,
        }),
        keyboard::Key::Named(Named::PageUp) => {
            Some(SessionMessage::ListPageMoved { pages: -1, gesture })
        }
        keyboard::Key::Named(Named::PageDown) => {
            Some(SessionMessage::ListPageMoved { pages: 1, gesture })
        }
        // type-ahead 只认单字符产出（组合输入取首字符）。
        keyboard::Key::Character(character) => character
            .chars()
            .next()
            .map(|ch| SessionMessage::TypeAheadChar { ch }),
        _ => None,
    }
}

/// 列表键与 type-ahead 的修饰键门：ctrl/alt/command 组合留给控件与快捷键；
/// shift 放行（移动键扩选，字符大小写在匹配层忽略）。
///
/// Enter/Backspace 不清 type-ahead：确认/返回是缓冲匹配结果的消费者
/// 而非竞争者，清了反而打断"跳转后回车"的连贯动作。
fn list_key_modifiers_clear(modifiers: keyboard::Modifiers) -> bool {
    !modifiers.control() && !modifiers.alt() && !modifiers.command()
}

/// 补全面板活跃时的按键映射（主软件 handle_path_suggestion_keyboard_
/// key 同构）：↓/无修饰 = Next，↑/无修饰 = Previous，Tab/无修饰 =
/// 补全 Next，Shift+Tab = 补全 Previous；带其他修饰键不拦截。
fn address_suggestion_key_message(
    key: &keyboard::Key,
    modifiers: keyboard::Modifiers,
) -> Option<SessionMessage> {
    let no_shortcut_modifiers =
        !modifiers.alt() && !modifiers.control() && !modifiers.command() && !modifiers.shift();
    let only_shift_modifier =
        modifiers.shift() && !modifiers.alt() && !modifiers.control() && !modifiers.command();
    match key.as_ref() {
        keyboard::Key::Named(keyboard::key::Named::ArrowDown) if no_shortcut_modifiers => {
            Some(SessionMessage::MoveSuggestionSelection {
                direction: PathSuggestionDirection::Next,
            })
        }
        keyboard::Key::Named(keyboard::key::Named::ArrowUp) if no_shortcut_modifiers => {
            Some(SessionMessage::MoveSuggestionSelection {
                direction: PathSuggestionDirection::Previous,
            })
        }
        keyboard::Key::Named(keyboard::key::Named::Tab) if only_shift_modifier => {
            Some(SessionMessage::CompleteSuggestion {
                direction: PathSuggestionDirection::Previous,
            })
        }
        keyboard::Key::Named(keyboard::key::Named::Tab) if no_shortcut_modifiers => {
            Some(SessionMessage::CompleteSuggestion {
                direction: PathSuggestionDirection::Next,
            })
        }
        _ => None,
    }
}

/// 方向键 → 光标消息：会话给出位移量（模式感知）；无位移语义时的
/// 二级动作也由会话仲裁（列表 = 目录行折叠开关；多栏 = 父子栏移动）。
fn cursor_move_message(
    session: &PickerSession,
    direction: IconGridDirection,
    gesture: SelectionGesture,
) -> Option<SessionMessage> {
    match session.cursor_move_delta(direction) {
        Some(delta) => Some(SessionMessage::ListCursorMoved { delta, gesture }),
        None => session.arrow_secondary_action(direction),
    }
}

fn dispatch_session_message(window_id: window::Id, message: SessionMessage) -> Task<Message> {
    Task::perform(async {}, move |_| Message::Session(window_id, message))
}

#[cfg(test)]
#[path = "keyboard_route/tests.rs"]
mod tests;
