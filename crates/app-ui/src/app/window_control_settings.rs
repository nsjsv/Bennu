use crate::task::Task;

use super::FileBrowser;
use crate::model::{Message, WindowControlKind, WindowControlSide};

impl FileBrowser {
    pub(super) fn toggle_window_control_visibility(
        &mut self,
        kind: WindowControlKind,
    ) -> Task<Message> {
        let visibility = self
            .user_config
            .window_controls
            .placement(kind)
            .visibility()
            .toggled();
        if self
            .user_config
            .window_controls
            .set_visibility(kind, visibility)
        {
            self.persist_user_preferences_command()
        } else {
            Task::none()
        }
    }

    pub(super) fn place_window_control(
        &mut self,
        kind: WindowControlKind,
        side: WindowControlSide,
        before: Option<WindowControlKind>,
    ) -> Task<Message> {
        if self.user_config.window_controls.place(kind, side, before) {
            self.persist_user_preferences_command()
        } else {
            Task::none()
        }
    }

    pub(super) fn reset_window_controls(&mut self) -> Task<Message> {
        if self.user_config.window_controls.reset() {
            self.persist_user_preferences_command()
        } else {
            Task::none()
        }
    }

    /// 所有带侧栏的窗口下一帧就换样子（外壳每帧按设置画）；文件选择对话框下次打开时读。
    pub(super) fn select_sidebar_style(
        &mut self,
        style: bennu_theme::window_controls::SidebarStyle,
    ) -> Task<Message> {
        if self.user_config.sidebar_style == style {
            return Task::none();
        }
        self.user_config.sidebar_style = style;
        self.persist_user_preferences_command()
    }
}

#[cfg(test)]
mod sidebar_style_tests {
    use super::*;
    use bennu_theme::window_controls::SidebarStyle;

    #[test]
    fn choosing_a_sidebar_style_saves_only_a_real_change() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

        drop(browser.select_sidebar_style(SidebarStyle::Embedded));
        assert!(!browser.user_preferences_save_in_flight);

        drop(browser.select_sidebar_style(SidebarStyle::Floating));
        assert_eq!(browser.user_config.sidebar_style, SidebarStyle::Floating);
        assert!(browser.user_preferences_save_in_flight);
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::config;
    

    #[test]
    fn settings_and_pointer_lifecycle_leave_window_controls_untouched() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        drop(browser.select_settings_category(crate::model::SettingsCategory::Appearance));
        drop(browser.close_settings_window());
        drop(browser.finish_pointer_drag_interactions());
        browser.clear_pointer_driven_interaction_state();

        assert_eq!(
            browser.user_config().window_controls,
            crate::model::WindowControlsConfig::default()
        );
    }

}
