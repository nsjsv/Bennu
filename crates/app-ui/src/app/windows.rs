use std::path::PathBuf;

use crate::task::{ask, Task};
use bennu_ui_types::window;

use super::space_shortage::SpaceShortageAnswer;
use super::FileBrowser;
use super::Modal;
use crate::model::{Message, SettingsCategory, SettingsSubpage};
use crate::shortcuts::{fixed_key, FixedKey, KeyArea, KeyPress, ShortcutAction, ShortcutTarget};
use crate::tondo_windows::{
    SettingPlace, SettingsWindow, SideWindow, SoughtSetting, TondoWindows, WindowsSnapshot,
    SETTINGS_WINDOW_KEY,
};
use crate::ui_request::UiRequest;
use bennu_state::{StoredWindowSize, WindowSizeStore};

// 预览窗口机械（设置/尺寸档位常量/开关适配状态机/初始 chrome 计时）
// 已迁 bennu-preview 的 PreviewEngine（engine/windows.rs）；此处
// re-export 维持本模块与 windows/tests 的既有调用路径。
pub(crate) use bennu_preview::engine::{
    default_preview_size, image_preview_size_from_dimensions, preview_content_size_from_window,
};
// 仅供 windows/tests 使用的尺寸档位纯函数（自引擎 re-export，保持测试
// 既有调用路径）。
#[cfg(test)]
pub(crate) use bennu_preview::engine::{
    animated_image_preview_size_from_dimensions, clamp_preview_size_to_minimum,
    image_preview_initial_fit_max_size, preview_min_size, video_preview_initial_fit_max_size,
    video_preview_size_from_frame,
};

pub(super) const MAIN_WINDOW_INITIAL_WIDTH: f32 = 1180.0;
pub(super) const MAIN_WINDOW_INITIAL_HEIGHT: f32 = 680.0;
impl FileBrowser {
    pub(crate) fn main_window_id(&self) -> window::Id {
        self.main_window
    }

    /// 窗口图标：跟着界面深浅（`sync_window_icons` 换 `window_icon_appearance`），所有窗口都给。
    pub(crate) fn window_icon(&self) -> Option<tondo::Image> {
        crate::app_icon::window_icon(self.window_icon_appearance)
    }
}

impl FileBrowser {
    /// 搜索框拿到、丢了键盘焦点。最近搜索的那一列跟着出来、收起；筛选条拿到时出来，之后等搜索关掉才收（焦点去了筛选
    /// 按钮上）。按快捷键临时叫出来的搜索框跟着筛选条走，没有筛选条的丢了焦点就收掉。
    pub(super) fn accept_search_input_focus(&mut self, focused: bool) {
        self.search_history_interaction.focus_changed(focused);
        match focused {
            true => self.prepare_search(),
            false => self.summoned_search_box = false,
        }
    }

    pub(super) fn open_settings(&mut self) -> Task<Message> {
        self.open_with = None;
        self.archive_creation = None;
        self.archive_extraction = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();
        self.cancel_address_editing();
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
            (SettingsCategory::About, _) => self.mark_release_seen(),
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
        self.sought_setting = None;
        self.refresh_visible_settings_page()
    }

    /// 跳到一类里的一处：那一页滚到它那里、亮一下。正编辑着没保存的动作时先问，不跳。
    pub(super) fn seek_setting(
        &mut self,
        category: SettingsCategory,
        place: SettingPlace,
    ) -> Task<Message> {
        let turn = self.sought_setting.as_ref().map_or(0, |last| last.turn + 1);
        let shown = self.select_settings_category(category);
        if self.settings_subpage.is_none() {
            self.sought_setting = Some(SoughtSetting { place, turn });
        }
        shown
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
        self.refresh_visible_settings_page()
    }

    /// 窗口图标跟着界面的深浅走（系统深浅、设置里改的都算）：update 出口比一次。外壳每次报窗口时按它给图标
    /// （[`Self::window_icon`]），图标变了平台自己换。
    pub(super) fn sync_window_icons(&mut self) {
        self.window_icon_appearance = self
            .application_theme
            .effective_mode(self.user_config.theme_mode);
    }

    /// 开着就提到前面；没开先量主窗口所在的屏幕多大、读出记住的大小（在后台读库），都有了再开
    /// （[`Self::open_settings_window`]）。
    pub(super) fn ensure_settings_window(&mut self) -> Task<Message> {
        if self.settings_window.is_some() {
            self.raise_tondo_window(SideWindow::Settings);
            return Task::none();
        }
        let store = self.state_database.clone().map(WindowSizeStore::from);
        ask(UiRequest::ReadScreen).then(move |screen| {
            let screen = screen.map(|screen| {
                let scale = screen.scale as f32;
                (
                    screen.pixels.0 as f32 / scale,
                    screen.pixels.1 as f32 / scale,
                )
            });
            Task::perform(
                crate::commands::read_window_sizes(store.clone(), SETTINGS_WINDOW_KEY),
                move |remembered| Message::SettingsWindowPlaced { screen, remembered },
            )
        })
    }

    /// 屏幕量好了，开设置窗口：这块屏幕上记过大小就照它开。量的时候又点了一次的，第二次回来时已经开着了。
    pub(super) fn open_settings_window(
        &mut self,
        screen: Option<(f32, f32)>,
        remembered: &[StoredWindowSize],
    ) -> Task<Message> {
        if self.settings_window.is_none() {
            self.settings_window = Some(SettingsWindow::open(
                self.interface_scale(),
                screen,
                remembered,
            ));
        }
        Task::none()
    }

    /// 关掉设置窗口（下一次 [`Self::sync_tondo_windows`] 时它从界面线程上收掉）；用户拖过大小就记下来，下次在
    /// 这块屏幕上照它开。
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

    /// 已经开着的 Tondo 窗口又要打开：提到前面。
    pub(super) fn raise_tondo_window(&self, window: SideWindow) {
        if let Some(windows) = &self.tondo_windows {
            windows.raise(window);
        }
    }

    /// `update` 出口：开着的 Tondo 窗口要显示的交过去（一样就不交）。一个都没开就丢掉界面线程；刚要开第一个
    /// 时起一个，挂在主窗口下面。
    pub(crate) fn sync_tondo_windows(&mut self) {
        let Some(snapshot) = WindowsSnapshot::of(self) else {
            self.tondo_windows = None;
            self.focused_side_window = None;
            return;
        };
        // 收掉的窗口不一定再报失焦。
        if let Some(focused) = self.focused_side_window {
            if !snapshot.open.contains(&focused) {
                self.focused_side_window = None;
            }
        }
        match &mut self.tondo_windows {
            Some(windows) => windows.show(snapshot),
            None => {
                self.tondo_windows_generation += 1;
                // 界面线程在自己的连接上：父窗口是主窗口导出的句柄，在快照里（`main_window_export`）。
                self.tondo_windows =
                    Some(TondoWindows::start(snapshot, self.tondo_windows_generation));
            }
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

    /// 属性窗口开着就提到前面；没开的话属性状态一有，下一次 [`Self::sync_tondo_windows`] 就开出来。
    pub(super) fn ensure_properties_window(&mut self) {
        self.raise_tondo_window(SideWindow::Properties);
    }

    /// 关属性窗口：停掉还在读的，状态一清窗口就收掉。
    pub(super) fn close_properties_window(&mut self) {
        self.clear_file_properties_state();
    }

    /// 用 Tondo 画的窗口被关掉：各自的收尾。
    pub(super) fn close_side_window(&mut self, window: SideWindow) -> Task<Message> {
        match window {
            SideWindow::Settings => return self.close_settings_window(),
            SideWindow::Properties => self.close_properties_window(),
            SideWindow::IconPicker => self.close_icon_picker(),
            SideWindow::LocalSend => self.close_local_send_window(),
            SideWindow::SendToPhone => self.close_send_to_phone_window(),
        }
        Task::none()
    }

    /// Tondo 窗口里控件没用掉的键：Esc 退一层（设置先收确认、二级页）或关窗口；属性窗口里的刷新键重读属性。
    /// 别的键这些窗口里不用。
    pub(super) fn side_window_key(&mut self, window: SideWindow, press: KeyPress) -> Task<Message> {
        if fixed_key(&press) == Some(FixedKey::Escape) {
            return match window {
                SideWindow::Settings => self.settings_escape_pressed(),
                _ => self.close_side_window(window),
            };
        }
        let refresh = self.keymap().target_for(KeyArea::FileBrowser, &press)
            == Some(ShortcutTarget::Builtin(ShortcutAction::Refresh));
        match window {
            SideWindow::Properties if refresh => self.refresh_file_properties(),
            _ => Task::none(),
        }
    }

    /// 打开传输、LocalSend 窗口前清理主窗口同层输入状态（与 Properties 打开先例一致）。
    pub(super) fn prepare_auxiliary_window_open(&mut self) -> Task<Message> {
        self.open_with = None;
        self.archive_creation = None;
        self.archive_extraction = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();
        self.cancel_address_editing();
        self.commit_rename_if_active()
    }

    /// 关「发送到手机」窗口：二维码服务随会话取消令牌收尾，状态整体清空，窗口跟着收掉。
    ///
    /// 失焦不关闭（传输期间窗口必须稳定），仅窗口管理器的关闭、Esc、业务完成后的手动关闭走这里。
    pub(super) fn close_send_to_phone_window(&mut self) {
        if let Some(session) = self.transfer_session.take() {
            session.cancel.cancel();
        }
        self.checked_devices
            .clear(super::transfer::DeviceListOwner::TransferWindow);
    }

    /// 宿主在预览窗口关闭时补引擎不持有的簿记：焦点收尾。窗口里的内容正是侧边面板要显示的
    /// 那个时内容还给面板，不清空重读（见 `main_window_takes_session_back`）。
    pub(super) fn close_preview_window(&mut self) -> Task<Message> {
        let closed_window = if self.main_window_takes_session_back() {
            self.preview_engine.hand_session_to_panel()
        } else {
            self.preview_engine.close_preview_window()
        };
        if let Some(window) = closed_window {
            self.clear_closed_window_focus(window);
        }
        Task::none()
    }

    pub(super) fn clear_closed_window_focus(&mut self, window: window::Id) {
        if self.focused_window == window {
            self.focused_window = self.main_window;
        }
        if self.system_focused_window == Some(window) {
            self.system_focused_window = None;
        }
    }

    /// 本程序的哪个窗口拿着键盘焦点：都没有才算在后台（发桌面通知的门槛）。
    pub(super) fn application_has_focus(&self) -> bool {
        self.system_focused_window.is_some() || self.focused_side_window.is_some()
    }

    /// 键盘焦点在小窗口里时，管着它们的那个界面线程。
    pub(crate) fn focused_side_windows(&self) -> Option<&TondoWindows> {
        self.tondo_windows
            .as_ref()
            .filter(|_| self.focused_side_window.is_some())
    }

    pub(super) fn handle_side_window_focused(&mut self, window: SideWindow) {
        self.focused_side_window = Some(window);
    }

    /// 迟到的失焦不能清掉后来聚焦的那个。
    pub(super) fn handle_side_window_unfocused(&mut self, window: SideWindow) {
        if self.focused_side_window == Some(window) {
            self.focused_side_window = None;
        }
    }

    pub(super) fn handle_window_focused(&mut self, window: window::Id) -> Task<Message> {
        self.focused_window = window;
        self.system_focused_window = Some(window);
        self.preview_engine.note_window_focused(window);
        if window == self.main_window {
            self.note_git_focus_returned();
        }
        Task::none()
    }

    pub(super) fn handle_window_unfocused(&mut self, window: window::Id) -> Task<Message> {
        if self.system_focused_window == Some(window) {
            self.system_focused_window = None;
        }
        let auto_close = self.user_config.preview_auto_close;
        if self
            .preview_engine
            .should_close_unfocused_window(window, auto_close)
        {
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
        if self.is_preview_window(self.focused_window) {
            return self.close_preview_window();
        }
        if self.address_editing.is_some() {
            self.cancel_address_editing();
            return Task::none();
        }
        self.dismiss_floating_layer()
            .unwrap_or_else(|| self.clear_selection_by_escape())
    }

    /// 主窗口上按下左键：错误提示条收起；预览窗口按失焦算（它从没拿到过焦点时等不到失焦）。
    pub(super) fn handle_main_window_pressed(&mut self) -> Task<Message> {
        self.dismiss_global_error();
        let auto_close = self.user_config.preview_auto_close;
        if self.preview_engine.closes_on_focus_loss(auto_close) {
            return self.close_preview_window();
        }
        Task::none()
    }

    /// 选中的从 `selected_before` 换成了别的，预览窗口照设置关掉。看这一条消息前后变没变，不看「选中的是不是
    /// 预览的」：固定着换了文件、再取消固定，不该当场关掉。
    pub(super) fn close_preview_left_behind(
        &mut self,
        selected_before: Option<PathBuf>,
    ) -> Task<Message> {
        let selected = self.tab().selected.as_deref();
        let auto_close = self.user_config.preview_auto_close;
        if selected != selected_before.as_deref()
            && self
                .preview_engine
                .should_close_after_file_switch(selected, auto_close)
        {
            return self.close_preview_window();
        }
        Task::none()
    }

    pub(super) fn dismiss_floating(&mut self) -> Task<Message> {
        self.dismiss_floating_layer().unwrap_or_else(Task::none)
    }

    /// 关掉最上面的一层（弹窗、任务列表、地址栏编辑、重命名）；什么都没关时返回 None，Esc 据此往下一层走
    /// （清空选择）。
    fn dismiss_floating_layer(&mut self) -> Option<Task<Message>> {
        if let Some(dismissed) = self.dismiss_modal() {
            return Some(dismissed);
        }

        // 下面几个的先后和界面画哪一个一样：要先答的都没有了才轮到它们。
        if self.shortcut_help.take().is_some() {
            return Some(Task::none());
        }
        if self.archive_creation.take().is_some()
            || self.convert.take().is_some()
            || self.launcher_editing.take().is_some()
        {
            return Some(Task::none());
        }
        if let Some(checksum) = self.checksum.take() {
            crate::app::checksum::cancel_running_checksum(&checksum);
            return Some(Task::none());
        }
        if self.open_with.take().is_some() {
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

        let dismissed_existing_interaction = self.address_editing.is_some()
            || self.operation_queue.is_panel_open()
            || self.renaming.is_some();
        self.operation_queue.close_panel();
        self.cancel_address_editing();
        let renamed = self.commit_rename_if_active();
        dismissed_existing_interaction.then_some(renamed)
    }

    /// 不答了：关掉看得见的那个要先答的框（[`FileBrowser::modal`]），后面还排着的接着问。
    fn dismiss_modal(&mut self) -> Option<Task<Message>> {
        match self.modal()? {
            Modal::Destructive(_) => self.destructive_action_confirmation = None,
            Modal::Incoming(question) => {
                return Some(self.handle_transfer_message(question.dismissal()))
            }
            Modal::ManyOpenings(_) => self.many_openings = None,
            Modal::RunProgram(_) => self.offered_program = None,
            Modal::AdminOpen(_) => self.admin_open_prompt = None,
            Modal::FileDrop(_) => self.file_drop_prompt = None,
            Modal::TransferConflict(_) => self.transfer_conflict = None,
            // 跳过这一个，后面也要密码的接着问。
            Modal::ArchiveExtraction(_) => self.advance_archive_password_prompt(),
            Modal::ArchiveMemberPassword(_) => self.archive_member_password = None,
            // 不再等这次连接：它在后台连上了也不打开。
            Modal::NetworkAddress(_) => self.network_address = None,
            // 等于取消那个任务：它还停着等回答。
            Modal::SpaceShortage(_) => {
                return Some(self.answer_space_shortage(SpaceShortageAnswer::Cancel))
            }
            Modal::EncryptedUnlock(_) => self.encrypted_unlock = None,
            Modal::BatchRename(_) => self.batch_rename = None,
            Modal::TagDeletion(_) => self.tag_deletion = None,
            Modal::TagEditor(_) => self.tag_editor = None,
            // 先收起展开的菜单，再按一次才关。
            Modal::AdvancedNewFolder(_) => {
                let state = self.advanced_new_folder.as_mut().expect("看得见的就是它");
                if !std::mem::take(&mut state.after_menu_open) {
                    self.advanced_new_folder = None;
                }
            }
            Modal::NetworkConnectionEditor(_) => self.network_connection_editor = None,
        }
        Some(Task::none())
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
        self.clear_main_window_preview();
        Task::none()
    }

    pub(super) fn close_auxiliary_window(&mut self, window_id: window::Id) -> Task<Message> {
        if !self.application_shutdown_phase.is_running() {
            return Task::none();
        }

        if window_id == self.main_window {
            return self.begin_application_shutdown();
        }

        if self.is_preview_window(window_id) {
            return self.close_preview_window();
        }
        Task::none()
    }

    pub(crate) fn is_preview_window(&self, window: window::Id) -> bool {
        self.preview_engine.preview_window == Some(window)
    }

    /// 主窗口按此刻的界面缩放排出来的大小（窗口根部 `report_window_layout_size` 记下的）：栏宽、
    /// 网格、分屏、命中都按它算。窗口的 Resized 事件不用来记大小，见那个模块的说明。
    pub(super) fn accept_main_window_layout_size(
        &mut self,
        size: bennu_ui_types::Size,
    ) -> Task<Message> {
        let width = size.width.max(1.0);
        let height = size.height.max(1.0);
        self.main_window_width = width;
        self.main_window_height = height;
        self.clamp_visible_pane_viewports();
        self.schedule_thumbnail_refresh()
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
            preview_engine.preview_size = resized_size;
            tracing::debug!(
                target: "app_ui::preview",
                window = ?window,
                width = preview_engine.preview_size.width,
                height = preview_engine.preview_size.height,
                "preview window resized"
            );
            return self.refresh_preview_thumbnail_for_size();
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests;
