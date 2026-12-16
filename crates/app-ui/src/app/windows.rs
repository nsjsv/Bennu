use iced::advanced::widget as advanced_widget;
use iced::advanced::widget::operation::{Focusable, Operation, Outcome};
use iced::{event, mouse, window, Rectangle, Size, Task};

use super::auxiliary_window::AuxiliaryWindow;
use super::FileBrowser;
use crate::model::{ContextMenuState, Message, SettingsCategory, SettingsSubpage};
use crate::settings_window::{SettingsSnapshot, SettingsWindow, SETTINGS_WINDOW_KEY};
use crate::view::{address_input_id, rename_input_id};
use bennu_preview::window_shell::{open_child_window, HEADER_BAR_HEIGHT};
use bennu_state::{StoredWindowSize, WindowSizeStore};

// 预览窗口机械（设置/尺寸档位常量/开关适配状态机/初始 chrome 计时）
// 已迁 bennu-preview 的 PreviewEngine（engine/windows.rs）；此处
// re-export 维持本模块与 windows/tests 的既有调用路径。
pub(crate) use bennu_preview::engine::{
    default_preview_size, image_preview_size_from_dimensions, preview_content_size_from_window,
    preview_size_matches, preview_window_size_for_content,
};
// 仅供 windows/tests 使用的尺寸档位纯函数（自引擎 re-export，保持测试
// 既有调用路径）。
use bennu_preview::engine::PreviewWindowIdentity;
#[cfg(test)]
pub(crate) use bennu_preview::engine::{
    animated_image_preview_size_from_dimensions, clamp_preview_size_to_minimum,
    image_preview_initial_fit_max_size, preview_min_size, video_preview_initial_fit_max_size,
    video_preview_size_from_frame,
};

const DEFAULT_PROPERTIES_WIDTH: f32 = 480.0;
const DEFAULT_PROPERTIES_HEIGHT: f32 = 620.0;
const MIN_PROPERTIES_WIDTH: f32 = 420.0;
const MIN_PROPERTIES_HEIGHT: f32 = 400.0;
const DEFAULT_TRANSFER_WIDTH: f32 = 420.0;
const DEFAULT_TRANSFER_HEIGHT: f32 = 560.0;
const MIN_TRANSFER_WIDTH: f32 = 360.0;
const MIN_TRANSFER_HEIGHT: f32 = 420.0;
pub(super) const MAIN_WINDOW_INITIAL_WIDTH: f32 = 1180.0;
pub(super) const MAIN_WINDOW_INITIAL_HEIGHT: f32 = 680.0;
const MAIN_WINDOW_APP_ID: &str = "bennu";
const PROPERTIES_WINDOW_APP_ID: &str = "bennu-properties";
const TRANSFER_WINDOW_APP_ID: &str = "bennu-transfer";
/// 预览窗口的宿主身份：app id 与窗口图标是 app-ui 进程属性，开窗
/// Settings 由引擎按此身份构造；图标随界面深浅换（`sync_window_icons`）。
pub(crate) fn preview_window_identity(icon: Option<window::Icon>) -> PreviewWindowIdentity {
    PreviewWindowIdentity {
        app_id: "bennu-preview".to_owned(),
        icon,
    }
}

pub(super) fn main_window_settings(icon: Option<window::Icon>) -> window::Settings {
    let mut settings = window::Settings {
        size: Size::new(MAIN_WINDOW_INITIAL_WIDTH, MAIN_WINDOW_INITIAL_HEIGHT),
        decorations: false,
        // 关闭请求交给退出流程：拖放线程借着这个窗口，要先停下它才能关，不能让 winit 直接关。
        exit_on_close_request: false,
        ..window::Settings::default()
    };
    settings.platform_specific.application_id = MAIN_WINDOW_APP_ID.to_owned();
    settings.icon = icon;
    settings
}

fn properties_window_settings(icon: Option<window::Icon>) -> window::Settings {
    let mut settings = window::Settings {
        size: Size::new(
            DEFAULT_PROPERTIES_WIDTH,
            DEFAULT_PROPERTIES_HEIGHT + HEADER_BAR_HEIGHT,
        ),
        min_size: Some(Size::new(
            MIN_PROPERTIES_WIDTH,
            MIN_PROPERTIES_HEIGHT + HEADER_BAR_HEIGHT,
        )),
        decorations: false,
        exit_on_close_request: true,
        ..window::Settings::default()
    };
    settings.platform_specific.application_id = PROPERTIES_WINDOW_APP_ID.to_owned();
    settings.icon = icon;
    settings
}

fn transfer_window_settings(icon: Option<window::Icon>) -> window::Settings {
    let mut settings = window::Settings {
        size: Size::new(
            DEFAULT_TRANSFER_WIDTH,
            DEFAULT_TRANSFER_HEIGHT + HEADER_BAR_HEIGHT,
        ),
        min_size: Some(Size::new(
            MIN_TRANSFER_WIDTH,
            MIN_TRANSFER_HEIGHT + HEADER_BAR_HEIGHT,
        )),
        decorations: false,
        // 关闭请求交给状态机：关窗同时要收尾二维码服务，不能让 winit 直接关。
        exit_on_close_request: false,
        ..window::Settings::default()
    };
    settings.platform_specific.application_id = TRANSFER_WINDOW_APP_ID.to_owned();
    settings.icon = icon;
    settings
}

enum TextInputFocusCheckResult {
    Address(crate::model::BrowserPaneId),
    Rename,
    Search(crate::model::SearchInputFocusCheckRequest),
}

struct TextInputFocusCheck {
    target: advanced_widget::Id,
    is_focused: bool,
    result: TextInputFocusCheckResult,
}

impl TextInputFocusCheck {
    fn new(target: iced::widget::Id, result: TextInputFocusCheckResult) -> Self {
        Self {
            target: target.into(),
            is_focused: false,
            result,
        }
    }
}

impl Operation<Message> for TextInputFocusCheck {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Message>)) {
        operate(self);
    }

    fn focusable(
        &mut self,
        id: Option<&advanced_widget::Id>,
        _bounds: Rectangle,
        state: &mut dyn Focusable,
    ) {
        if id == Some(&self.target) {
            self.is_focused = state.is_focused();
        }
    }

    fn finish(&self) -> Outcome<Message> {
        let message = match self.result {
            TextInputFocusCheckResult::Address(pane_id) => {
                Message::AddressInputFocusChecked(pane_id, self.is_focused)
            }
            TextInputFocusCheckResult::Rename => Message::RenameInputFocusChecked(self.is_focused),
            TextInputFocusCheckResult::Search(request) => {
                Message::SearchInputFocusChecked(request, self.is_focused.into())
            }
        };
        Outcome::Some(message)
    }
}

fn rename_input_focus_check_command() -> Task<Message> {
    advanced_widget::operate(TextInputFocusCheck::new(
        rename_input_id(),
        TextInputFocusCheckResult::Rename,
    ))
}

fn address_input_focus_check_command(pane_id: crate::model::BrowserPaneId) -> Task<Message> {
    advanced_widget::operate(TextInputFocusCheck::new(
        address_input_id(pane_id),
        TextInputFocusCheckResult::Address(pane_id),
    ))
}

fn search_input_focus_check_command(
    request: crate::model::SearchInputFocusCheckRequest,
) -> Task<Message> {
    advanced_widget::operate(TextInputFocusCheck::new(
        crate::view::search_input_id(),
        TextInputFocusCheckResult::Search(request),
    ))
}

impl FileBrowser {
    pub(super) fn request_search_input_focus_check(
        &mut self,
        origin: crate::model::SearchInputFocusCheckOrigin,
    ) -> Task<Message> {
        let request = self
            .search_history_interaction
            .begin_input_focus_check(origin);
        search_input_focus_check_command(request)
    }

    pub(crate) fn window_title(&self, window: window::Id) -> String {
        match self.auxiliary_window(window) {
            Some(AuxiliaryWindow::Properties) => tr!("Properties - Bennu"),
            Some(AuxiliaryWindow::Preview) => tr!("Preview - Bennu"),
            Some(AuxiliaryWindow::Transfer) => tr!("Send to Phone - Bennu"),
            Some(AuxiliaryWindow::LocalSend) => tr!("LocalSend - Bennu"),
            None if self.active_search().is_some() => tr!("Search - Bennu"),
            None => "Bennu".to_owned(),
        }
    }

    pub(super) fn open_settings(&mut self) -> Task<Message> {
        self.context_menu = None;
        self.open_with = None;
        self.archive_creation = None;
        self.archive_extraction = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();
        self.cancel_file_drag_interaction();
        self.sidebar_bookmark_drag = None;
        self.sidebar_bookmark_drop_slot = None;
        self.selection_marquee = None;
        let _ = self.cancel_address_editing();
        let refresh_visible_page = self.refresh_visible_settings_page();
        Task::batch([
            self.commit_rename_if_active(),
            self.ensure_settings_window(),
            refresh_visible_page,
        ])
    }

    /// 设置窗口正在显示的那一页（分类 + 二级页）要先读的数据：搜索服务状态、日志、装了的字体和终端。
    /// 打开窗口、换分类、进二级页都走这里，“哪页要什么”只写在这一处。
    fn refresh_visible_settings_page(&mut self) -> Task<Message> {
        match (self.selected_settings_category, &self.settings_subpage) {
            // 关着索引时这一页只有开关，没有要问服务的。
            (SettingsCategory::Index, _) if self.search_service.is_off() => Task::none(),
            (SettingsCategory::Index, _) => Task::batch([
                self.refresh_search_service_status(),
                self.refresh_search_path_configuration(),
                self.refresh_busiest_directories(),
            ]),
            (SettingsCategory::About, Some(SettingsSubpage::Logs)) => {
                self.refresh_application_logs()
            }
            (SettingsCategory::Appearance, _) => self.read_installed_fonts(),
            (SettingsCategory::General, _) => crate::commands::installed_terminals_command(),
            _ => Task::none(),
        }
    }

    pub(super) fn select_settings_category(&mut self, category: SettingsCategory) -> Task<Message> {
        if self.action_editor_holds_back(category) {
            return Task::none();
        }
        self.shortcut_capture = None;
        self.search_service.cancel_force_restart_confirmation();
        self.search_service.cancel_turn_off();
        self.troubleshooting_info_copied = false;
        if category != SettingsCategory::General {
            self.invalidate_startup_directory_validation();
        }
        self.selected_settings_category = category;
        self.settings_subpage = None;
        self.refresh_visible_settings_page()
    }

    pub(super) fn select_settings_subpage(&mut self, subpage: SettingsSubpage) -> Task<Message> {
        self.settings_subpage = Some(subpage);
        self.refresh_visible_settings_page()
    }

    pub(super) fn close_settings_subpage(&mut self) -> Task<Message> {
        // 编辑页是“动作”分类下的二级页：返回就是回到动作列表。
        if self.action_editor_holds_back(SettingsCategory::Actions) {
            return Task::none();
        }
        self.settings_subpage = None;
        Task::none()
    }

    /// 现在开窗用的图标。
    pub(super) fn window_icon(&self) -> Option<window::Icon> {
        crate::app_icon::window_icon(self.window_icon_appearance)
    }

    /// 窗口图标跟着界面的深浅走（系统深浅、设置里改的都算）：update 出口比一次，变了才给每个窗口换，
    /// 预览引擎以后开的窗口也换。
    pub(super) fn sync_window_icons(&mut self) -> Task<Message> {
        let appearance = self
            .application_theme
            .effective_mode(self.user_config.theme_mode);
        if self.window_icon_appearance == appearance {
            return Task::none();
        }
        self.window_icon_appearance = appearance;
        let Some(icon) = crate::app_icon::window_icon(appearance) else {
            return Task::none();
        };
        self.preview_engine.window_identity.icon = Some(icon.clone());
        let windows = std::iter::once(self.main_window).chain(
            self.open_auxiliary_windows()
                .into_iter()
                .map(|(_, window)| window),
        );
        Task::batch(windows.map(|window| window::set_icon(window, icon.clone())))
    }

    /// 开着就提到前面；没开先量主窗口所在的屏幕多大、读出记住的大小（在后台读库），都有了再开
    /// （[`Self::open_settings_window`]）。
    pub(super) fn ensure_settings_window(&mut self) -> Task<Message> {
        if let Some(window) = &self.settings_window {
            window.raise();
            return Task::none();
        }
        let store = self.state_database.clone().map(WindowSizeStore::from);
        window::monitor_size(self.main_window).then(move |screen| {
            Task::perform(
                crate::commands::read_window_sizes(store.clone(), SETTINGS_WINDOW_KEY),
                move |remembered| Message::SettingsWindowPlaced { screen, remembered },
            )
        })
    }

    /// 屏幕量好了，开设置窗口：这块屏幕上记过大小就照它开。量的时候又点了一次的，第二次回来时已经开着了。
    pub(super) fn open_settings_window(
        &mut self,
        screen: Option<iced::Size>,
        remembered: &[StoredWindowSize],
    ) -> Task<Message> {
        if self.settings_window.is_some() {
            return Task::none();
        }
        self.settings_window_generation += 1;
        // 设置窗口在自己的 Wayland 连接上，主窗口导出一个句柄给它导入、当父窗口。
        let parent =
            iced_winit::wayland::export_toplevel(self.main_window).map(tondo::Parent::Wayland);
        self.settings_window = Some(SettingsWindow::open(
            SettingsSnapshot::of(self),
            self.settings_window_generation,
            parent,
            screen.map(|size| (size.width, size.height)),
            remembered,
        ));
        Task::none()
    }

    /// 丢掉设置窗口（它的界面线程跟着关窗口、退出）；用户拖过大小就记下来，下次在这块屏幕上照它开。
    pub(super) fn drop_settings_window(&mut self) -> Task<Message> {
        let remember = self
            .settings_window
            .take()
            .and_then(|window| window.size_to_remember());
        match (remember, self.state_database.clone()) {
            (Some(remembered), Some(database)) => crate::commands::save_window_size_command(
                WindowSizeStore::from(database),
                SETTINGS_WINDOW_KEY,
                remembered,
            ),
            _ => Task::none(),
        }
    }

    /// 设置窗口开着时把它要显示的交过去（`update` 出口调；一样就不交）。
    pub(super) fn sync_settings_window(&mut self) {
        if self.settings_window.is_none() {
            return;
        }
        let snapshot = SettingsSnapshot::of(self);
        if let Some(window) = &mut self.settings_window {
            window.show(snapshot);
        }
    }

    pub(super) fn close_settings_window(&mut self) -> Task<Message> {
        self.shortcut_capture = None;
        self.settings_reset = None;
        self.search_service.cancel_force_restart_confirmation();
        self.search_service.cancel_turn_off();
        self.invalidate_startup_directory_validation();
        self.drop_settings_window()
    }

    pub(super) fn ensure_properties_window(&mut self) -> Task<Message> {
        if let Some(window) = self.properties_window {
            self.focused_window = window;
            return window::gain_focus(window);
        }

        let (window, command) = open_child_window(
            self.main_window,
            properties_window_settings(self.window_icon()),
        );
        self.properties_window = Some(window);
        self.focused_window = window;
        command.discard()
    }

    pub(super) fn close_properties_window(&mut self) -> Task<Message> {
        self.clear_file_properties_state();
        let Some(window) = self.properties_window.take() else {
            return Task::none();
        };
        self.clear_closed_window_focus(window);
        window::close(window)
    }

    /// 打开传输、LocalSend 窗口前清理主窗口同层输入状态（与 Properties 打开先例一致）。
    pub(super) fn prepare_auxiliary_window_open(&mut self) -> Task<Message> {
        self.context_menu = None;
        self.open_with = None;
        self.archive_creation = None;
        self.archive_extraction = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();
        self.cancel_file_drag_interaction();
        self.sidebar_bookmark_drag = None;
        self.sidebar_bookmark_drop_slot = None;
        self.selection_marquee = None;
        let _ = self.cancel_address_editing();
        self.commit_rename_if_active()
    }

    pub(super) fn ensure_transfer_window(&mut self) -> Task<Message> {
        if let Some(window) = self.transfer_window {
            self.focused_window = window;
            return window::gain_focus(window);
        }

        let (window, command) = open_child_window(
            self.main_window,
            transfer_window_settings(self.window_icon()),
        );
        self.transfer_window = Some(window);
        self.focused_window = window;
        command.discard()
    }

    /// 关闭传输窗口：二维码服务随会话取消令牌收尾，状态整体清空。
    ///
    /// 失焦不关闭（传输期间窗口必须稳定），仅 close request / Escape /
    /// 业务完成后的手动关闭走这里。
    pub(super) fn close_transfer_window(&mut self) -> Task<Message> {
        if let Some(session) = self.transfer_session.take() {
            session.cancel.cancel();
        }
        self.checked_devices
            .clear(super::transfer::DeviceListOwner::TransferWindow);
        let Some(window) = self.transfer_window.take() else {
            return Task::none();
        };
        self.clear_closed_window_focus(window);
        window::close(window)
    }

    /// 预览窗里按预览键关预览,与事件是否被控件捕获无关;除非文本预览搜索条的输入框
    /// 在打字:先查真实焦点再决定。
    pub(super) fn close_preview_window_from_its_keyboard(&mut self) -> Task<Message> {
        bennu_preview::text_find_bar::unless_find_input_focused(
            Message::PreviewWindowCloseKeyConfirmed,
        )
    }

    /// 焦点查完回来时预览窗可能已经不在前台了。
    pub(super) fn close_focused_preview_window(&mut self) -> Task<Message> {
        if self.preview_engine.preview_window == Some(self.focused_window) {
            self.close_preview_window()
        } else {
            Task::none()
        }
    }

    /// 宿主在预览窗口关闭时补引擎不持有的簿记：焦点收尾。窗口里的内容正是侧边面板要显示的
    /// 那个时内容还给面板，不清空重读（见 `panel_takes_back_window_session`）。
    pub(super) fn close_preview_window(&mut self) -> Task<Message> {
        let (closed_window, command) = if self.panel_takes_back_window_session() {
            self.preview_engine.hand_session_to_panel()
        } else {
            self.preview_engine.close_preview_window()
        };
        if let Some(window) = closed_window {
            self.clear_closed_window_focus(window);
        }
        command.map(Message::Preview)
    }

    pub(super) fn clear_closed_window_focus(&mut self, window: window::Id) {
        self.maximized_windows.remove(&window);
        if self.focused_window == window {
            self.focused_window = self.main_window;
        }
        if self.system_focused_window == Some(window) {
            self.system_focused_window = None;
        }
    }

    pub(super) fn handle_window_focused(&mut self, window: window::Id) -> Task<Message> {
        self.focused_window = window;
        self.system_focused_window = Some(window);
        if window == self.main_window {
            self.note_git_focus_returned();
            self.request_search_input_focus_check(
                crate::model::SearchInputFocusCheckOrigin::MainWindowFocused,
            )
        } else {
            Task::none()
        }
    }

    pub(super) fn handle_window_unfocused(&mut self, window: window::Id) -> Task<Message> {
        if self.system_focused_window == Some(window) {
            self.system_focused_window = None;
        }
        if window == self.main_window {
            self.search_history_interaction.reset();
        }
        if self.preview_engine.should_close_unfocused_window(window) {
            self.close_preview_window()
        } else {
            Task::none()
        }
    }

    /// 设置窗口里按了 Esc：先收确认，再退二级页，最后关窗口。
    pub(super) fn settings_escape_pressed(&mut self) -> Task<Message> {
        if self.search_service.cancel_turn_off()
            || self.search_service.cancel_force_restart_confirmation()
        {
            return Task::none();
        }
        if self.settings_subpage.is_some() {
            return self.close_settings_subpage();
        }
        self.close_settings_window()
    }

    pub(super) fn handle_focused_window_escape_pressed(&mut self) -> Task<Message> {
        match self.auxiliary_window(self.focused_window) {
            Some(
                kind @ (AuxiliaryWindow::Properties
                | AuxiliaryWindow::Preview
                | AuxiliaryWindow::Transfer
                | AuxiliaryWindow::LocalSend),
            ) => return self.close_auxiliary_window_of(kind),
            None => {}
        }
        if self.address_editing.is_some() {
            return self.cancel_address_editing();
        }
        self.dismiss_floating_layer()
            .unwrap_or_else(|| self.clear_selection_by_escape())
    }

    pub(super) fn handle_window_pointer_pressed(
        &mut self,
        window: window::Id,
        button: mouse::Button,
        status: event::Status,
    ) -> Task<Message> {
        if window != self.main_window {
            return Task::none();
        }
        if button == mouse::Button::Left {
            self.dismiss_global_error();
        }

        if self.preview_engine.preview_window == Some(self.focused_window) {
            return Task::none();
        }

        if button == mouse::Button::Left && self.start_ctrl_shift_pane_drag(status) {
            return Task::none();
        }

        // 点击终端抽屉以外区域时释放其键盘焦点,文件区快捷键随之恢复。
        self.release_terminal_panel_focus_if_outside();

        let pointer_command = match (button, status) {
            (
                mouse::Button::Left | mouse::Button::Right | mouse::Button::Middle,
                event::Status::Captured,
            ) => {
                let mut input_focus_checks = Vec::with_capacity(3);
                if self.renaming.is_some() {
                    input_focus_checks.push(rename_input_focus_check_command());
                }
                if let Some(editing) = &self.address_editing {
                    input_focus_checks.push(address_input_focus_check_command(editing.pane_id));
                }
                if self.search_history_interaction.pointer_is_over_popup() {
                    Task::batch(input_focus_checks)
                } else {
                    input_focus_checks.push(self.request_search_input_focus_check(
                        crate::model::SearchInputFocusCheckOrigin::Pointer,
                    ));
                    Task::batch(input_focus_checks)
                }
            }
            (mouse::Button::Left, event::Status::Ignored) => {
                let focus_check = self.request_search_input_focus_check(
                    crate::model::SearchInputFocusCheckOrigin::Pointer,
                );
                Task::batch([self.dismiss_floating(), focus_check])
            }
            (mouse::Button::Right | mouse::Button::Middle, event::Status::Ignored) => self
                .request_search_input_focus_check(
                    crate::model::SearchInputFocusCheckOrigin::Pointer,
                ),
            _ => Task::none(),
        };

        if self.preview_engine.preview_window.is_some()
            && !self.preview_engine.preview_window_pinned
        {
            Task::batch([self.close_preview_window(), pointer_command])
        } else {
            pointer_command
        }
    }

    pub(super) fn dismiss_floating(&mut self) -> Task<Message> {
        self.dismiss_floating_layer().unwrap_or_else(Task::none)
    }

    /// 关掉最上面的一层（弹窗、菜单、拖拽、重命名、图标展开树）；什么都没关时返回 None，
    /// Esc 据此往下一层走（清空选择）。点击外部也走这里，但不清空选择。
    fn dismiss_floating_layer(&mut self) -> Option<Task<Message>> {
        self.dismiss_overlay_layer()
            .or_else(|| self.escape_icon_grid_expansion())
    }

    /// [`Self::dismiss_floating_layer`] 里不碰文件区的那几层：弹窗、菜单、拖拽、地址栏编辑、
    /// 重命名。文字控件吃掉 Esc 时只走这几层。
    pub(super) fn dismiss_overlay_layer(&mut self) -> Option<Task<Message>> {
        if self.shortcut_help_open {
            self.shortcut_help_open = false;
            return Some(Task::none());
        }

        if self.destructive_action_confirmation.is_some() {
            self.destructive_action_confirmation = None;
            return Some(Task::none());
        }

        // 接收确认 Modal 的 Escape/外部清理按拒绝收敛：服务侧挂起会话
        // 要及时释放，不能静默丢弃。
        if self.incoming_transfer.is_some() {
            return Some(self.reject_pending_incoming_transfer());
        }

        // 收到的文字：Esc/外部点击关掉当前这条，下一条接着显示。
        if !self.incoming_messages.is_empty() {
            self.close_incoming_message();
            return Some(Task::none());
        }

        if self.file_drop_prompt.is_some() {
            self.file_drop_prompt = None;
            return Some(Task::none());
        }

        if self.admin_open_prompt.is_some() {
            self.admin_open_prompt = None;
            return Some(Task::none());
        }

        if self.many_openings.take().is_some() {
            return Some(Task::none());
        }

        if self.transfer_conflict.is_some() {
            self.transfer_conflict = None;
            return Some(Task::none());
        }

        if self.archive_creation.is_some() {
            self.archive_creation = None;
            return Some(Task::none());
        }

        if self.convert.is_some() {
            self.convert = None;
            return Some(Task::none());
        }

        if let Some(checksum) = self.checksum.take() {
            crate::app::checksum::cancel_running_checksum(&checksum);
            return Some(Task::none());
        }

        if self.archive_extraction.is_some() {
            // 跳过这一个，后面也要密码的接着问。
            self.advance_archive_password_prompt();
            return Some(Task::none());
        }

        if self.archive_member_password.is_some() {
            self.archive_member_password = None;
            return Some(Task::none());
        }

        if self.encrypted_unlock.is_some() {
            self.encrypted_unlock = None;
            return Some(Task::none());
        }

        // 关掉网络地址的框：不再等这次连接（它在后台连上了也不打开）。
        if self.network_address.is_some() {
            self.network_address = None;
            return Some(Task::none());
        }

        // 关掉「空间不够」框等于取消那个任务：它还停着等回答。
        if !self.space_shortage.is_empty() {
            return Some(
                self.answer_space_shortage(crate::app::space_shortage::SpaceShortageAnswer::Cancel),
            );
        }

        if self.batch_rename.is_some() {
            self.batch_rename = None;
            return Some(Task::none());
        }

        // 编辑标签：先收起展开的颜色，再按一次才关（没改的不写）。
        if let Some(editor) = &mut self.tag_editor {
            if editor.colors_open.take().is_none() {
                self.tag_editor = None;
            }
            return Some(Task::none());
        }

        if let Some(state) = &mut self.advanced_new_folder {
            // 同 GTK：Esc 先收起展开的菜单，再按一次才关对话框。
            if state.after_menu_open {
                state.after_menu_open = false;
            } else {
                self.advanced_new_folder = None;
            }
            return Some(Task::none());
        }

        if self.network_connection_editor.is_some() {
            self.network_connection_editor = None;
            return Some(Task::none());
        }

        if self.open_with.is_some() {
            self.open_with = None;
            return Some(Task::none());
        }

        // 超级输入框排在别的对话框下面（它们会盖住它）：先关上面的。
        if self.super_box.take().is_some() {
            return Some(Task::none());
        }

        if self
            .search_history_interaction
            .popup_is_visible(&self.user_config.search_history)
        {
            self.search_history_interaction.dismiss_popup();
            return Some(Task::none());
        }

        let dismissed_existing_interaction = self.context_menu.is_some()
            || self.address_editing.is_some()
            || self.operation_queue.is_panel_open()
            || self.file_drag.is_some()
            || self.file_drop_session.is_some()
            || self.sidebar_bookmark_drag.is_some()
            || self.sidebar_bookmark_drop_slot.is_some()
            || self.selection_marquee.is_some()
            || self.renaming.is_some();
        self.context_menu = None;
        self.operation_queue.close_panel();
        self.cancel_file_drag_interaction();
        self.sidebar_bookmark_drag = None;
        self.sidebar_bookmark_drop_slot = None;
        self.selection_marquee = None;
        let dismiss_command = Task::batch([
            self.cancel_address_editing(),
            self.commit_rename_if_active(),
        ]);
        dismissed_existing_interaction.then_some(dismiss_command)
    }

    /// Esc 的最后几层：没有别的东西可关时，先退 vim 的 `/` 跳转、待定键、范围选择，再清掉
    /// 打字跳转的缓冲，最后清空选择。弹窗、菜单开着时不会走到这里。
    fn clear_selection_by_escape(&mut self) -> Task<Message> {
        let now = std::time::Instant::now();
        if self.vim.escape(now) {
            return Task::none();
        }
        if self.type_ahead.is_active(now) {
            self.type_ahead.clear();
            return Task::none();
        }
        let tab = self.tab();
        if tab.selected.is_none() && tab.selected_paths.is_empty() {
            return Task::none();
        }
        self.clear_file_selection();
        self.preview_engine.clear_preview();
        Task::none()
    }

    pub(super) fn close_auxiliary_window(&mut self, window_id: window::Id) -> Task<Message> {
        if !self.application_shutdown_phase.is_running() {
            return Task::none();
        }

        if window_id == self.main_window {
            return self.begin_application_shutdown();
        }

        match self.auxiliary_window(window_id) {
            Some(kind) => self.close_auxiliary_window_of(kind),
            None => Task::none(),
        }
    }

    /// 主窗口按此刻的界面缩放排出来的大小（窗口根部 `report_window_layout_size` 记下的）：栏宽、
    /// 网格、分屏、命中都按它算。窗口的 Resized 事件不用来记大小，见那个模块的说明。
    pub(super) fn accept_main_window_layout_size(&mut self, size: iced::Size) -> Task<Message> {
        let width = size.width.max(1.0);
        let height = size.height.max(1.0);
        // 「»」菜单列的是打开那一刻收起的项，窗口一变大小就不对了。
        if (width, height) != (self.main_window_width, self.main_window_height)
            && matches!(
                self.context_menu,
                Some(ContextMenuState::ToolbarOverflow(_))
            )
        {
            self.context_menu = None;
        }
        self.main_window_width = width;
        self.main_window_height = height;
        Task::batch([
            self.clamp_visible_pane_viewports(),
            self.request_breadcrumb_drop_target_bounds_measurement(),
            self.schedule_thumbnail_refresh(),
        ])
    }

    pub(super) fn handle_auxiliary_window_resized(
        &mut self,
        window: window::Id,
        width: f32,
        height: f32,
    ) -> Task<Message> {
        if self.preview_engine.preview_window == Some(window) {
            let preview_engine = &mut self.preview_engine;
            let resized_size = preview_content_size_from_window(
                preview_engine.preview_window_profile,
                width,
                height,
            );
            if let Some(pending_size) = preview_engine.pending_preview_resize {
                if preview_size_matches(resized_size, pending_size) {
                    preview_engine.pending_preview_resize = None;
                    preview_engine.preview_size = resized_size;
                } else {
                    tracing::debug!(
                        target: "app_ui::preview",
                        window = ?window,
                        actual_width = resized_size.width,
                        actual_height = resized_size.height,
                        pending_width = pending_size.width,
                        pending_height = pending_size.height,
                        "preview resize still pending"
                    );
                    return window::resize(window, preview_window_size_for_content(pending_size));
                }
            } else {
                preview_engine.preview_size = resized_size;
            }
            preview_engine.refresh_preview_window_bottom_controls();
            tracing::debug!(
                target: "app_ui::preview",
                window = ?window,
                width = preview_engine.preview_size.width,
                height = preview_engine.preview_size.height,
                "preview window resized"
            );
            return Task::batch([
                self.resize_document_preview(),
                self.refresh_preview_thumbnail_for_size(),
            ]);
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests;
