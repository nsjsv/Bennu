//! 启动时造出整个界面的状态。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use ::file_operations::FileOperationQueue;
use bennu_theme::{AppearanceMode, ApplicationTheme, SystemLook};
use bennu_ui_types::{keyboard, window};
use desktop_linux::{DesktopActivationEvent, DesktopActivationRuntime};
use file_core::ScanOptions;

use crate::app::application_shutdown::ApplicationShutdownPhase;
use crate::app::windows::{
    default_preview_size, MAIN_WINDOW_INITIAL_HEIGHT, MAIN_WINDOW_INITIAL_WIDTH,
};
use crate::command_line::ApplicationLaunchRequest;
use crate::commands::startup_environment_command;
use crate::config::UiLanguage;
use crate::model::{
    ApplicationLogViewState, BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab,
    ContextMenuSettingsPage, DirectoryOrderPhase, Message, PreviewWindowProfile, SettingsCategory,
    TrashRefreshState,
};
use crate::network_connections::NetworkConnectionState;
use crate::operation_history::FileOperationHistory;
use crate::sidebar_devices::SidebarDeviceState;
use crate::startup_rendering::StartupRendering;
use crate::task::Task;
use crate::thumbnail_cache::ThumbnailCache;
use crate::{config, startup_trace};

use super::{
    actions, dock_hover, file_operations, font_settings, gallery, gallery_neighbours, info_panel,
    quick_actions_panel, selection, shelf, startup, tags, transfer, transfer_service, FileBrowser,
};

impl FileBrowser {
    /// Tondo 外壳用：主窗口由 Tondo 开，这里只给它一个编号（状态机里按编号认主窗口）。跟着来的激活直接交上。
    pub(crate) fn boot_for_tondo(
        application_launch_request: ApplicationLaunchRequest,
        file_manager_activation: Option<Arc<DesktopActivationRuntime>>,
        initial_desktop_activation: Option<DesktopActivationEvent>,
        startup_rendering: StartupRendering,
    ) -> (Self, Task<Message>) {
        let (mut browser, initial_tasks) = Self::new_with_main_window(
            config::ui_thread_startup_config(),
            window::Id::unique(),
            application_launch_request,
            file_manager_activation,
            startup_rendering,
        );
        if let Some(event @ DesktopActivationEvent::EditFiles(..)) = initial_desktop_activation {
            browser.application_shutdown_phase = ApplicationShutdownPhase::NotOpened;
            // 先读到设置：窗口一出来就是用户的语言、配色、字体。
            let edit = Task::done(Message::DesktopActivationReceived(event));
            return (browser, startup_environment_command().chain(edit));
        }
        let activation = initial_desktop_activation
            .map(Message::DesktopActivationReceived)
            .map(Task::done)
            .unwrap_or_else(Task::none);
        (browser, Task::batch([initial_tasks, activation]))
    }

    #[cfg(test)]
    pub(crate) fn new(user_config: config::UserConfig) -> (Self, Task<Message>) {
        Self::new_with_launch_request(user_config, ApplicationLaunchRequest::ConfiguredStartup)
    }

    #[cfg(test)]
    pub(crate) fn new_with_launch_request(
        user_config: config::UserConfig,
        application_launch_request: ApplicationLaunchRequest,
    ) -> (Self, Task<Message>) {
        Self::new_with_main_window(
            user_config,
            window::Id::unique(),
            application_launch_request,
            None,
            StartupRendering {
                preference: config::DEFAULT_RENDERING_GPU_PREFERENCE,
                backend: crate::startup_rendering::StartupRenderingBackend::Software,
            },
        )
    }

    /// 启动时界面的深浅：系统深浅还没读到，和界面一样按浅色起步。
    fn startup_appearance(user_config: &config::UserConfig) -> AppearanceMode {
        ApplicationTheme::new(SystemLook::UNKNOWN).effective_mode(user_config.theme_mode)
    }

    fn new_with_main_window(
        user_config: config::UserConfig,
        main_window: window::Id,
        application_launch_request: ApplicationLaunchRequest,
        file_manager_activation: Option<Arc<DesktopActivationRuntime>>,
        startup_rendering: StartupRendering,
    ) -> (Self, Task<Message>) {
        startup_trace::mark_once("file_browser_new_started");
        // 认领主实例时用的可能是命令行的 `--new-window`；之后别的程序叫 `FileManager1` 时按设置走。
        if let Some(activation) = &file_manager_activation {
            activation.set_launch_window_policy(user_config.launch_window_policy.desktop());
        }
        let window_icon_appearance = Self::startup_appearance(&user_config);
        let placeholder_dir = PathBuf::from("/");
        let options = ScanOptions::default();
        let initial_view_mode = user_config.browser_view_mode;
        let (search_service, start_search_service) =
            Self::search_service_as_configured(&user_config);
        let mut initial_tab = BrowserTab::directory(0, placeholder_dir.clone());
        initial_tab.choose_view_mode(initial_view_mode);
        initial_tab.directory_order_phase = DirectoryOrderPhase::Ready {
            field: options.sort_field,
            direction: options.sort_direction,
        };
        // 引擎配置快照自 UserConfig 填充（此后每次偏好持久化同步刷新，
        // 见 config_persistence.rs），预览域行为参数单一来源仍是持久化层。
        let preview_engine_config = bennu_preview::engine::PreviewEngineConfig {
            directory_expand_levels: user_config.preview_directory_expand_levels,
            extension_rules: user_config.preview_extension_rules.clone(),
            size_limits: user_config.preview_size_limits,
        };
        let initial_pane = BrowserPane::new(BrowserPaneId::PRIMARY, initial_tab);
        let mut browser = Self {
            home_dir: placeholder_dir,
            trash_refresh: TrashRefreshState::default(),
            trash_batch_rescan_pending: false,
            hovered_entry: None,
            cursor_paste_directory: None,
            preview_engine: bennu_preview::engine::PreviewEngine::new(
                preview_engine_config,
                default_preview_size(PreviewWindowProfile::Regular),
            ),
            next_directory_metadata_request_generation: 1,
            directory_metadata_in_flight: Default::default(),
            entry_attribute_reads: Default::default(),
            folder_photos: Default::default(),
            photo_shapes: Default::default(),
            folder_styles: Default::default(),
            git_status: Default::default(),
            entry_metadata_revision: 0,
            main_window,
            file_manager_activation,
            focused_window: main_window,
            system_focused_window: None,
            focused_side_window: None,
            thumbnail_cache: ThumbnailCache::new(thumbnails::thumbnail_cache_dir()),
            grid_shown: HashMap::new(),
            open_with: None,
            many_openings: None,
            offered_program: None,
            super_box: None,
            super_box_commands: Default::default(),
            file_drop_prompt: None,
            admin_open_prompt: None,
            archive_creation: None,
            convert: None,
            launcher_editing: None,
            checksum: None,
            archive_extraction: None,
            archive_member_password: None,
            encrypted_unlock: None,
            space_shortage: std::collections::VecDeque::new(),
            network_address: None,
            network_address_attempts: 0,
            network_neighborhoods: Default::default(),
            batch_rename: None,
            advanced_new_folder: None,
            tag_editor: None,
            known_tags: Default::default(),
            all_tags: Vec::new(),
            tag_lines: Default::default(),
            tag_tree: Default::default(),
            menu_tags: tags::MenuTags::default(),
            tag_naming: None,
            tag_deletion: None,
            tag_names_changes: HashMap::new(),
            incoming_orders: Default::default(),
            pending_created_entry_after: None,
            sidebar_locations: Vec::new(),
            shelf: shelf::Shelf::default(),
            own_drag: None,
            sidebar_devices: SidebarDeviceState::loading(),
            network_connections: NetworkConnectionState::default(),
            network_connection_editor: None,
            sidebar_width_when_shown: user_config.sidebar_width,
            right_dock: crate::right_dock::RightDock::new(user_config.right_dock.clone()),
            gallery_pictures: gallery::GalleryPictures::default(),
            gallery_neighbours: gallery_neighbours::GalleryNeighbours::default(),
            measured_main_window_preview: None,
            info_panel: info_panel::InfoPanelState::default(),
            menu_target: None,
            dock_hover: dock_hover::DockHoverState::default(),
            quick_actions: quick_actions_panel::QuickActionsPanel::default(),
            selection_traits: selection::SelectionTraitsCache::default(),
            folder_tree: None,
            crumb_folders: None,
            renaming: None,
            clipboard_batch: None,
            transfer_conflict: None,
            destructive_action_confirmation: None,
            settings_window: None,
            tondo_windows: None,
            tondo_windows_generation: 0,
            main_window_export: None,
            properties: None,
            properties_load_generation: 0,
            transfer_tasks: transfer::TransferTasks::default(),
            checked_devices: transfer::CheckedDevices::default(),
            local_send: None,
            local_send_page: transfer::LocalSendPage::Devices,
            transfer_history: transfer::TransferHistory::default(),
            link_receiving: transfer::LinkReceiving::default(),
            favorite_alias_inputs: HashMap::new(),
            transfer_runtime: None,
            local_send_inbox: transfer_service::LocalSendInbox::default(),
            transfer_receiver_role: transfer::ReceiverRole::Unclaimed,
            transfer_session: None,
            incoming_transfers: std::collections::VecDeque::new(),
            send_verification_shown: None,
            verification_look: transfer::VerificationLook::default(),
            incoming_messages: std::collections::VecDeque::new(),
            transfer_device_alias_input: String::new(),
            transfer_port_input: String::new(),
            transfer_pin_input: None,
            transfer_pin_invalid: false,
            transfer_port_invalid: false,
            transfer_download_dir_input: String::new(),
            transfer_download_dir_invalid: false,
            panes: vec![initial_pane],
            pane_layout: BrowserPaneLayout::Single {
                active: BrowserPaneId::PRIMARY,
            },
            pulled_tab: None,
            options: options.clone(),
            folder_displays: crate::model::FolderDisplays::default(),
            application_launch_request,
            startup_location: startup::StartupLocation::Unresolved,
            waiting_activations: Vec::new(),
            user_config: user_config.clone(),
            preview_size_limit_inputs: config::preview_size_limit_inputs(
                &user_config.preview_size_limits,
            ),
            preview_size_limit_errors: [const { None }; config::PreviewSizeLimitKind::ALL.len()],
            preview_extension_inputs: [const { String::new() }; 7],
            preview_extension_input_errors: [const { None }; 7],
            preview_extension_expanded: [false; 7],
            preview_directory_expand_levels_input: user_config
                .preview_directory_expand_levels
                .to_string(),
            preview_directory_expand_levels_error: None,
            startup_custom_directory_input: user_config
                .startup_custom_directory
                .to_string_lossy()
                .into_owned(),
            startup_custom_directory_error: None,
            pending_startup_directory_validation: None,
            startup_directory_validation_generation: 0,
            rendering_gpu_preference: user_config.rendering_gpu_preference,
            restart_notice_visible: false,
            troubleshooting_info_copied: false,
            update_check: Default::default(),
            installed_fonts: font_settings::InstalledFontList::default(),
            installed_terminals: Vec::new(),
            startup_rendering,
            address_editing: None,
            next_address_editing_session_id: 1,
            column_width_overrides: HashMap::new(),
            column_width_reference_content_width: MAIN_WINDOW_INITIAL_WIDTH,
            terminal_emulator: user_config.terminal_emulator.clone(),
            terminal_panel: crate::terminal_panel::TerminalPanelState::new(),
            selected_settings_category: SettingsCategory::General,
            context_menu_settings_page: ContextMenuSettingsPage::FileEntry,
            settings_reset: None,
            context_menu_preview_expansion: None,
            settings_subpage: None,
            sought_setting: None,
            search_service,
            search_history_interaction: crate::model::SearchHistoryInteraction::default(),
            summoned_search_box: false,
            toolbar_editing: None,
            icon_pickers_opened: 0,
            next_search_workspace_session_id: 1,
            focused_column_directory: None,
            last_pointer_clicked_column_directory: None,
            rename_input: String::new(),
            rename_input_history: file_operations::RenameInputHistory::default(),
            rename_rejection: None,
            global_error_notification: None,
            next_global_error_notification_generation: 0,
            application_logs: ApplicationLogViewState::new(
                crate::runtime_logging::journald_initialization_warning(),
            ),
            system_language: UiLanguage::English,
            cursor_position: None,
            main_window_video_fullscreen: false,
            main_window_width: MAIN_WINDOW_INITIAL_WIDTH,
            main_window_height: MAIN_WINDOW_INITIAL_HEIGHT,
            keyboard_modifiers: keyboard::Modifiers::default(),
            shortcut_capture: None,
            column_return_targets: HashMap::new(),
            pending_keyboard_column_focus: None,
            operation_queue: FileOperationQueue::new(),
            launcher_progress: desktop_linux::LauncherProgress::default(),
            state_database: None,
            operation_history: FileOperationHistory::new(),
            undo_offer: None,
            action_library: crate::actions::ActionLibrary::empty(),
            action_runs: actions::ActionRuns::default(),
            rules: actions::Rules::default(),
            action_hint: None,
            list_directory_summary_cache: crate::model::ListDirectorySummaryCache::default(),
            user_preferences_save_in_flight: false,
            pending_user_preferences_save: None,
            user_preferences_seen: user_config.user_preferences(),
            app_config_seen: config::AppConfig::from_user_config(&user_config),
            user_preferences_persistence: config::SettingsPersistence::Writable,
            app_config_persistence: config::SettingsPersistence::Writable,
            pending_browser_session_save: false,
            browser_session_saves_in_flight: 0,
            last_browser_session_save: None,
            next_tab_id: 1,
            type_ahead: file_core::type_ahead::TypeAheadBuffer::default(),
            vim: crate::shortcuts::VimState::default(),
            shortcut_help: None,
            closed_tabs: Vec::new(),
            next_pane_id: 1,
            // 读到系统设置之前按浅色。
            application_theme: ApplicationTheme::new(SystemLook::UNKNOWN),
            system_icon_theme: None,
            icon_theme_wanted: false,
            window_icon_appearance,
            application_shutdown_phase: ApplicationShutdownPhase::Running,
            articles_open: 0,
        };
        browser.preview_engine.owner_window = Some(main_window);
        browser.refresh_current_language();
        browser.apply_media_preferences_to_preview();
        browser.relist_tags();
        browser.refresh_column_width_reference_content_width();
        startup_trace::mark_once("file_browser_new_ready");
        let startup = browser.startup_tasks();
        let launcher_progress = Task::future(browser.launcher_progress.publish())
            .map(|outcome| {
                // 图标上少一条进度，活照样在干，用不着在界面上说。
                if let Err(error) = outcome {
                    tracing::warn!(
                        target: "app_ui::launcher_progress",
                        event = "launcher_progress_stopped",
                        %error,
                        "taskbar progress stopped"
                    );
                }
            })
            .discard();
        (
            browser,
            Task::batch([startup, start_search_service, launcher_progress]),
        )
    }

    /// 开主窗口要的活：先读设置，别的读到以后再起（[`Self::accept_startup_environment`]）。
    pub(super) fn startup_tasks(&self) -> Task<Message> {
        let thumbnail_cache_trimming = Task::future(thumbnails::keep_thumbnail_cache_trimmed(
            self.thumbnail_cache.cache_dir().to_path_buf(),
        ))
        .discard();
        Task::batch([startup_environment_command(), thumbnail_cache_trimming])
    }
}
