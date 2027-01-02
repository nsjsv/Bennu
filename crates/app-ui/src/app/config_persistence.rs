use std::sync::Arc;

use crate::task::Task;
use bennu_state::{PreferencesChange, UserSettingsStore};

use super::FileBrowser;
use crate::commands::{save_app_config_command, save_user_preferences_command};
use crate::config;
use crate::model::Message;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::{AccentColor, ColorSchemePreset};
use desktop_linux::IconTheme;

impl FileBrowser {
    pub(super) fn select_color_scheme_preset(
        &mut self,
        preset: ColorSchemePreset,
    ) -> Task<Message> {
        if self.user_config.color_scheme == preset {
            return Task::none();
        }
        self.user_config.color_scheme = preset;
        // 选这一套就是要系统的强调色，自己挑的让开。
        if preset == ColorSchemePreset::System {
            self.user_config.accent_color = AccentColor::Scheme;
        }
        self.persist_user_preferences_command()
    }

    /// 自己挑强调色。正用着「系统强调色」那套时换回默认配色：两套只差这个颜色，挑了就不是系统的了。
    pub(super) fn select_accent_color(&mut self, accent: AccentColor) -> Task<Message> {
        if self.user_config.accent_color == accent {
            return Task::none();
        }
        self.user_config.accent_color = accent;
        if self.user_config.color_scheme == ColorSchemePreset::System {
            self.user_config.color_scheme = ColorSchemePreset::Default;
        }
        self.persist_user_preferences_command()
    }

    pub(super) fn toggle_hand_pointer_on_controls(&mut self) -> Task<Message> {
        self.user_config.hand_pointer_on_controls = !self.user_config.hand_pointer_on_controls;
        self.persist_user_preferences_command()
    }

    pub(super) fn toggle_animations(&mut self) -> Task<Message> {
        self.user_config.animations = !self.user_config.animations;
        self.persist_user_preferences_command()
    }

    pub(super) fn select_theme_mode(
        &mut self,
        theme_mode: bennu_theme::ThemeMode,
    ) -> Task<Message> {
        if self.user_config.theme_mode == theme_mode {
            return Task::none();
        }
        self.user_config.theme_mode = theme_mode;
        self.persist_user_preferences_command()
    }

    pub(super) fn select_file_icon_style(&mut self, style: FileIconStyle) -> Task<Message> {
        if self.user_config.file_icon_style == style {
            return Task::none();
        }
        self.user_config.file_icon_style = style;
        self.persist_user_preferences_command()
    }

    /// 要不要读着系统的图标主题：文件图标选了「跟随系统」，或者有文件夹自己选了主题里的图标。
    pub(super) fn uses_icon_theme(&self) -> bool {
        self.user_config.file_icon_style == FileIconStyle::System || self.icon_theme_wanted
    }

    /// 系统的图标主题；用不着、还没读到时没有。
    pub(crate) fn icon_theme_in_use(&self) -> Option<&Arc<IconTheme>> {
        self.system_icon_theme
            .as_ref()
            .filter(|_| self.uses_icon_theme())
    }

    /// 设置的变都以持久化或采纳别的进程的改动收尾，这里是别处拿着的设置快照的唯一刷新点：
    /// 预览引擎（展开层数/后缀规则/大小上限）、`FileManager1` 开不开新窗口，保证它们读到落盘值。
    pub(super) fn refresh_setting_snapshots(&mut self) {
        self.preview_engine.config = bennu_preview::engine::PreviewEngineConfig {
            directory_expand_levels: self.user_config.preview_directory_expand_levels,
            extension_rules: self.user_config.preview_extension_rules.clone(),
            size_limits: self.user_config.preview_size_limits,
        };
        if let Some(activation) = &self.file_manager_activation {
            activation.set_launch_window_policy(self.user_config.launch_window_policy.desktop());
        }
    }

    pub(super) fn persist_user_preferences_command(&mut self) -> Task<Message> {
        self.refresh_setting_snapshots();
        if let config::SettingsPersistence::Blocked(recovery) = &self.user_preferences_persistence {
            // 原设置读不了或没能备份：写回会覆盖它，修改本次只在界面上生效。
            let message = recovery.message(self.active_language());
            self.show_global_error(message);
            return Task::none();
        }
        let preferences = self.user_config.user_preferences();
        if self.user_preferences_save_in_flight {
            self.pending_user_preferences_save = Some(preferences);
            return Task::none();
        }

        self.user_preferences_save_in_flight = true;
        self.save_user_preferences_snapshot_command(preferences)
    }

    pub(super) fn continue_user_preferences_save(&mut self) -> Task<Message> {
        let Some(preferences) = self.pending_user_preferences_save.take() else {
            self.user_preferences_save_in_flight = false;
            return Task::none();
        };
        self.save_user_preferences_snapshot_command(preferences)
    }

    fn save_user_preferences_snapshot_command(
        &self,
        preferences: config::UserPreferences,
    ) -> Task<Message> {
        save_user_preferences_command(
            PreferencesChange {
                seen: self.user_preferences_seen.clone(),
                current: preferences,
            },
            self.state_database.clone().map(UserSettingsStore::from),
        )
    }

    /// 启动时读设置、配置的结果：决定本次能否写回，并把要告诉用户的事合成一条提示。
    pub(super) fn accept_settings_recoveries(&mut self, recoveries: Vec<config::SettingsRecovery>) {
        self.user_preferences_persistence = config::SettingsPersistence::for_source(
            &recoveries,
            config::SettingsSource::Preferences,
        );
        self.app_config_persistence =
            config::SettingsPersistence::for_source(&recoveries, config::SettingsSource::AppConfig);
        if recoveries.is_empty() {
            return;
        }
        let language = self.active_language();
        let message = recoveries
            .iter()
            .map(|recovery| recovery.message(language))
            .collect::<Vec<_>>()
            .join("\n");
        self.show_global_error(message);
    }

    pub(super) fn persist_app_config_command(&mut self) -> Task<Message> {
        if let config::SettingsPersistence::Blocked(recovery) = &self.app_config_persistence {
            // 原配置文件读不了或没能备份：写回会覆盖它，修改本次只在界面上生效。
            let message = recovery.message(self.active_language());
            self.show_global_error(message);
            return Task::none();
        }
        save_app_config_command(PreferencesChange {
            seen: self.app_config_seen.clone(),
            current: config::AppConfig::from_user_config(&self.user_config),
        })
    }

    /// 存成功：写下的那份就是这个进程此后"上次写下的设置"。
    pub(super) fn record_saved_user_preferences(&mut self, saved: config::UserPreferences) {
        self.user_preferences_seen = saved;
    }

    pub(super) fn record_saved_app_config(&mut self, saved: config::AppConfig) {
        self.app_config_seen = saved;
    }
}

#[cfg(test)]
mod file_icon_style_tests {
    use super::*;

    #[test]
    fn the_system_icon_theme_is_used_only_while_something_is_drawn_from_it() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        drop(browser.update(Message::FileIconStyleSelected(FileIconStyle::System)));
        assert!(browser.icon_theme_in_use().is_none());

        let theme = Arc::new(IconTheme::load(None));
        drop(browser.update(Message::SystemIconThemeChanged(theme)));
        assert!(browser.icon_theme_in_use().is_some());

        drop(browser.update(Message::FileIconStyleSelected(FileIconStyle::Colored)));
        assert!(browser.icon_theme_in_use().is_none());

        // 画到一个自己选了主题图标的文件夹。
        drop(browser.update(Message::IconThemeWanted));
        assert!(browser.icon_theme_in_use().is_some());
    }

    #[test]
    fn choosing_a_file_icon_style_saves_only_a_real_change() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        assert_eq!(browser.user_config.file_icon_style, FileIconStyle::Colored);

        drop(browser.update(Message::FileIconStyleSelected(FileIconStyle::Colored)));
        assert!(!browser.user_preferences_save_in_flight);

        drop(browser.update(Message::FileIconStyleSelected(FileIconStyle::Monochrome)));
        assert_eq!(
            browser.user_config.file_icon_style,
            FileIconStyle::Monochrome
        );
        assert!(browser.user_preferences_save_in_flight);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_and_mode_selection_persist_only_real_changes() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        drop(browser.select_color_scheme_preset(ColorSchemePreset::Default));
        drop(browser.select_theme_mode(browser.user_config.theme_mode));
        assert!(!browser.user_preferences_save_in_flight);

        drop(browser.select_color_scheme_preset(ColorSchemePreset::Catppuccin));
        assert_eq!(
            browser.user_config.color_scheme,
            ColorSchemePreset::Catppuccin
        );
        assert!(browser.user_preferences_save_in_flight);
    }

    #[test]
    fn user_preferences_save_coalesces_to_the_latest_pending_snapshot() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        drop(browser.persist_user_preferences_command());
        assert!(browser.user_preferences_save_in_flight);
        assert!(browser.pending_user_preferences_save.is_none());

        browser.user_config.show_hidden_files = true;
        drop(browser.persist_user_preferences_command());
        browser.user_config.sidebar_width = 240.0;
        drop(browser.persist_user_preferences_command());

        let pending = browser
            .pending_user_preferences_save
            .as_ref()
            .expect("latest preferences snapshot");
        assert!(pending.show_hidden_files);
        assert_eq!(pending.sidebar_width, 240.0);

        drop(browser.accept_user_preferences_saved(Ok(browser.user_config.user_preferences())));
        assert!(browser.user_preferences_save_in_flight);
        assert!(browser.pending_user_preferences_save.is_none());

        drop(browser.accept_user_preferences_saved(Ok(browser.user_config.user_preferences())));
        assert!(!browser.user_preferences_save_in_flight);
    }

    #[test]
    fn failed_user_preferences_save_still_advances_to_the_latest_snapshot() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        drop(browser.persist_user_preferences_command());
        browser.user_config.show_hidden_files = true;
        drop(browser.persist_user_preferences_command());

        drop(browser.accept_user_preferences_saved(Err("read-only".to_owned())));

        assert!(browser.user_preferences_save_in_flight);
        assert!(browser.pending_user_preferences_save.is_none());
        assert!(browser
            .current_error()
            .is_some_and(|error| error.contains("read-only")));
    }

    #[test]
    fn restored_settings_are_announced_once_with_the_backup_path() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        browser.accept_settings_recoveries(vec![config::SettingsRecovery::Restored {
            source: config::SettingsSource::Preferences,
            reset: config::ResetSettings::All,
            backup: std::path::PathBuf::from("/data/bennu/user-preferences-1.json"),
        }]);

        assert!(browser
            .current_error()
            .is_some_and(|notice| notice.contains("/data/bennu/user-preferences-1.json")));
        drop(browser.persist_user_preferences_command());
        assert!(browser.user_preferences_save_in_flight);
    }

    #[test]
    fn settings_that_could_not_be_backed_up_are_never_written_back() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.accept_settings_recoveries(vec![config::SettingsRecovery::NotBackedUp {
            source: config::SettingsSource::Preferences,
            error: "permission denied".to_owned(),
        }]);
        browser.dismiss_global_error();

        browser.user_config.show_hidden_files = true;
        drop(browser.persist_user_preferences_command());

        assert!(!browser.user_preferences_save_in_flight);
        assert!(browser
            .current_error()
            .is_some_and(|notice| notice.contains("permission denied")));
    }

    /// 启动时自己要存的（第一次导入收藏）、库打不开，都不把说清楚原因的那条顶掉。
    #[test]
    fn nothing_at_startup_replaces_the_notice_about_settings() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.accept_settings_recoveries(vec![config::SettingsRecovery::Unavailable {
            source: config::SettingsSource::Preferences,
            error: "disk full".to_owned(),
        }]);
        let notice = browser.current_error().map(str::to_owned);

        drop(browser.accept_sidebar_locations(Vec::new()));
        drop(browser.accept_state_database(Err("disk full".to_owned())));

        assert!(browser.user_config.sidebar_favorites.is_some());
        assert_eq!(browser.current_error(), notice.as_deref());
    }

    #[test]
    fn a_config_file_that_could_not_be_backed_up_is_never_written_back() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.accept_settings_recoveries(vec![config::SettingsRecovery::NotBackedUp {
            source: config::SettingsSource::AppConfig,
            error: "read-only file system".to_owned(),
        }]);
        browser.dismiss_global_error();

        drop(browser.persist_app_config_command());

        assert!(browser
            .current_error()
            .is_some_and(|notice| notice.contains("read-only file system")));
        assert_eq!(
            browser.user_preferences_persistence,
            config::SettingsPersistence::Writable
        );
    }

    #[test]
    fn both_restored_sources_are_announced_in_one_notice() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        browser.accept_settings_recoveries(vec![
            config::SettingsRecovery::Restored {
                source: config::SettingsSource::AppConfig,
                reset: config::ResetSettings::All,
                backup: std::path::PathBuf::from("/config/bennu/config.toml.1.bak"),
            },
            config::SettingsRecovery::Restored {
                source: config::SettingsSource::Preferences,
                reset: config::ResetSettings::All,
                backup: std::path::PathBuf::from("/data/bennu/user-preferences-1.json"),
            },
        ]);

        let notice = browser.current_error().expect("notice");
        assert!(notice.contains("/config/bennu/config.toml.1.bak"));
        assert!(notice.contains("/data/bennu/user-preferences-1.json"));
    }
}
