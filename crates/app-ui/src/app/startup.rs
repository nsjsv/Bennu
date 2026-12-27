use crate::task::Task;

use super::FileBrowser;
use crate::commands::{
    sidebar_devices_command, sidebar_locations_command, startup_session_plan_command,
    state_database_command,
};
use crate::config::{SettingsPersistence, UserConfig};
use crate::model::{
    FolderSorts, LoadedStateDatabase, Message, SidebarLocation, StartupEnvironment,
    StartupSessionPlan, StartupSessionPlanRequest, StartupSessionSource,
};
use crate::startup_trace;
use bennu_sidebar::{home_sidebar_location, sidebar_favorite_configs};

/// 启动时窗口里摆什么。摆上就替换整个窗格集合，所以只摆一次，按启动那一刻的设置摆。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StartupLocation {
    /// 设置还没读到。
    Unresolved,
    /// 在后台查设置里的启动位置：自定义目录在不在、上次的标签还剩哪些。
    Awaiting(StartupSessionPlanRequest),
    Shown,
}

impl FileBrowser {
    pub(super) fn accept_startup_environment(
        &mut self,
        startup_environment: StartupEnvironment,
    ) -> Task<Message> {
        startup_trace::mark_once("startup_environment_loaded");
        let home = startup_environment.home;
        self.system_language = startup_environment.system_language;
        let state_database_path = startup_environment.state_database_path;
        let settings_recoveries = startup_environment.settings_recoveries;

        let start_search_service = self.apply_loaded_user_config(startup_environment.user_config);
        match startup_environment.folder_sorts {
            Ok(stored) => self.folder_sorts = FolderSorts::from_stored(stored),
            Err(error) => {
                self.show_global_error(tr!("Could not read the saved sort orders: %1", error));
            }
        }
        self.home_dir = home.clone();
        let configured_favorites = self.user_config.sidebar_favorites.clone();
        self.sidebar_locations = vec![home_sidebar_location(&home)];
        let explicit_startup_session = self
            .application_launch_request
            .explicit_browser_session(self.tab().chosen_view_mode());
        let startup_command = if let Some(session) = explicit_startup_session {
            self.apply_startup_session_plan(StartupSessionPlan::Session(session), &home)
        } else {
            let startup_request = self.startup_session_plan_request(&home);
            match startup_request.source {
                StartupSessionSource::Home => self.apply_startup_session_plan(
                    StartupSessionPlan::Directory {
                        directory: home.clone(),
                        error: None,
                    },
                    &home,
                ),
                StartupSessionSource::CustomDirectory(_) => {
                    self.startup_location = StartupLocation::Awaiting(startup_request.clone());
                    startup_session_plan_command(startup_request)
                }
                StartupSessionSource::PreviousSession => {
                    self.startup_location = StartupLocation::Awaiting(startup_request);
                    Task::none()
                }
            }
        };
        let state_database_startup_request = self.awaited_previous_session().cloned();
        // 放在启动目录处理之后：那里同步弹出的提示不会顶掉设置提示。
        self.accept_settings_recoveries(settings_recoveries);

        Task::batch([
            startup_command,
            start_search_service,
            sidebar_locations_command(home, configured_favorites),
            sidebar_devices_command(),
            self.refresh_network_mount_states(),
            self.startup_auto_connect_network_connections(),
            state_database_command(state_database_path, state_database_startup_request),
            // 上次以管理员身份拷出来的副本；它们只在这次运行里有用。
            Task::future(desktop_linux::remove_admin_file_copies()).discard(),
            self.read_toolbar_pictures(),
        ])
    }

    pub(super) fn accept_sidebar_locations(
        &mut self,
        sidebar_locations: Vec<SidebarLocation>,
    ) -> Task<Message> {
        let imported_favorites = if self.user_config.sidebar_favorites.is_none() {
            Some(sidebar_favorite_configs(&sidebar_locations))
        } else {
            None
        };
        self.sidebar_locations = sidebar_locations;
        if let Some(favorites) = imported_favorites {
            self.user_config.sidebar_favorites = Some(favorites);
            match self.user_preferences_persistence {
                SettingsPersistence::Writable => self.persist_user_preferences_command(),
                // 不是用户改的：存不了也不用再说，启动时已经说过为什么了。
                SettingsPersistence::Blocked(_) => Task::none(),
            }
        } else {
            Task::none()
        }
    }

    pub(super) fn accept_state_database(
        &mut self,
        operation_store: Result<LoadedStateDatabase, String>,
    ) -> Task<Message> {
        match operation_store {
            Ok(loaded_store) => {
                let persisted_column_width_overrides = loaded_store.column_width_overrides;
                let persisted_reference_content_width =
                    loaded_store.column_width_reference_content_width;
                let classified_startup_session = loaded_store.classified_startup_session;
                self.state_database = Some(loaded_store.database);
                let folder_sorts_saved = self.save_folder_sorts();
                if !persisted_column_width_overrides.is_empty() {
                    self.apply_column_width_overrides(
                        persisted_column_width_overrides,
                        persisted_reference_content_width,
                    );
                }
                let session_command = classified_startup_session
                    .map(|classified| self.accept_startup_plan(classified))
                    .unwrap_or_else(Task::none);
                return Task::batch([
                    session_command,
                    folder_sorts_saved,
                    self.maybe_flush_pending_browser_session_save(),
                    self.load_transfer_history(),
                    self.load_past_super_box_runs(),
                ]);
            }
            Err(error) => {
                match self.user_preferences_persistence {
                    SettingsPersistence::Writable => {
                        self.show_global_error(tr!("Failed to open the state database: %1", error))
                    }
                    // 设置就在这个库里，读它的时候已经说了，还说了设置存不进去。
                    SettingsPersistence::Blocked(_) => {}
                }
                if self.awaited_previous_session().is_some() {
                    let home_dir = self.home_dir.clone();
                    return self
                        .fallback_startup_directory_after_session_store_error(&home_dir, error);
                }
            }
        }
        Task::none()
    }

    fn apply_loaded_user_config(&mut self, mut user_config: UserConfig) -> Task<Message> {
        user_config.save_view_state = user_config.startup_location_policy.saves_view_state();
        // 刚从库里、配置文件里读到（或启动修复刚写下）的就是它们现在的内容。
        self.user_preferences_seen = user_config.user_preferences();
        self.app_config_seen = crate::config::AppConfig::from_user_config(&user_config);
        self.sidebar_width_when_shown = self.sidebar_width_for_window(user_config.sidebar_width);
        self.right_dock = crate::right_dock::RightDock::new(user_config.right_dock.clone());
        self.terminal_emulator = user_config.terminal_emulator.clone();
        self.rendering_gpu_preference = user_config.rendering_gpu_preference;
        self.options.include_hidden = user_config.show_hidden_files;
        self.options.sort_field = user_config.list_view_preferences.sort().field;
        self.options.sort_direction = user_config.list_view_preferences.sort().direction;
        self.tab_mut()
            .choose_view_mode(user_config.browser_view_mode);
        self.preview_size_limit_inputs =
            crate::config::preview_size_limit_inputs(&user_config.preview_size_limits);
        self.preview_size_limit_errors =
            [const { None }; crate::config::PreviewSizeLimitKind::ALL.len()];
        self.preview_directory_expand_levels_input =
            user_config.preview_directory_expand_levels.to_string();
        self.preview_directory_expand_levels_error = None;
        self.invalidate_startup_directory_validation();
        self.startup_custom_directory_input = user_config
            .startup_custom_directory
            .to_string_lossy()
            .into_owned();
        self.startup_custom_directory_error = None;
        self.network_connections =
            crate::network_connections::NetworkConnectionState::from_saved_connections(
                user_config.network_connections.clone(),
            );
        let (search_service, start_search_service) =
            Self::search_service_as_configured(&user_config);
        self.search_service = search_service;
        self.user_config = user_config;
        self.relist_tags();
        self.apply_media_preferences_to_preview();
        self.refresh_current_language();
        // 设置页设备名输入框显示生效别名（配置值优先，缺省 hostname）。
        self.transfer_device_alias_input = self.effective_transfer_device_alias();
        self.transfer_port_input = self.user_config.transfer_port.to_string();
        self.transfer_download_dir_input = self.configured_transfer_download_dir();
        self.transfer_pin_input = self.user_config.transfer_receive_pin.clone();
        // 常驻 LocalSend 服务随启动环境就绪后启动（此处用户配置已加载）。
        self.start_or_restart_local_send_service();
        start_search_service
    }
}

#[cfg(test)]
mod cli_tests;

#[cfg(test)]
mod tests;
