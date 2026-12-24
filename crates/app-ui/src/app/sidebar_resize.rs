use bennu_tondo::rail::rail_margin;

use crate::task::Task;

use super::FileBrowser;
use crate::config;
use crate::model::Message;

impl FileBrowser {
    /// Tondo 画的窗口：拖着侧栏边时，跟着变宽窄，先不存。
    pub(super) fn drag_sidebar_width(&mut self, width: f32) {
        self.sidebar_width_when_shown = self.sidebar_width_for_window(width);
    }

    /// Tondo 画的窗口：拖完松开，存下来。
    pub(super) fn choose_sidebar_width(&mut self, width: f32) -> Task<Message> {
        self.drag_sidebar_width(width);
        self.user_config.sidebar_width = self.sidebar_width_when_shown;
        self.persist_user_preferences_command()
    }

    pub(crate) fn sidebar_visible(&self) -> bool {
        self.user_config.sidebar_visible
    }

    /// 侧栏露着时占多宽，悬浮的连同两边空的。
    pub(crate) fn sidebar_width_with_margins(&self) -> f32 {
        self.sidebar_width_when_shown + self.sidebar_margins()
    }

    /// 侧栏左右一共空多少：悬浮的四周露出纸。
    fn sidebar_margins(&self) -> f32 {
        2.0 * rail_margin(self.user_config.sidebar_style)
    }

    /// 布局、命中区域用的侧栏宽度，悬浮时连同两边空的：内容区从离窗口左边这么远开始。侧栏隐藏时是 0。
    pub(crate) fn sidebar_layout_width(&self) -> f32 {
        if self.sidebar_visible() {
            self.sidebar_width_with_margins()
        } else {
            0.0
        }
    }

    /// F9：隐藏 / 显示侧栏，重启后保持。隐藏不改宽度，再显示时还是原来那么宽。
    pub(super) fn toggle_sidebar(&mut self) -> Task<Message> {
        self.user_config.sidebar_visible = !self.user_config.sidebar_visible;
        self.clamp_visible_pane_viewports();
        Task::batch([
            self.persist_user_preferences_command(),
            self.schedule_thumbnail_refresh(),
        ])
    }

    pub(crate) fn sidebar_width_for_window(&self, width: f32) -> f32 {
        let room = self.main_window_width - self.sidebar_margins();
        let max_sidebar_width = (room - config::MIN_COLUMN_WIDTH)
            .max(config::MIN_SIDEBAR_WIDTH)
            .min(config::MAX_SIDEBAR_WIDTH);
        config::normalize_sidebar_width(width).min(max_sidebar_width)
    }
}

#[cfg(test)]
mod tests {
    use bennu_theme::window_controls::SidebarStyle;
    use bennu_ui_types::keyboard::{key, Key, Modifiers};

    use super::*;

    #[test]
    fn f9_hides_the_sidebar_and_keeps_its_width() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.main_window_width = 1000.0;
        browser.main_window_height = 700.0;
        browser.sidebar_width_when_shown = 220.0;

        drop(browser.handle_keyboard_key_pressed(
            Key::Named(key::Named::F9),
            Key::Named(key::Named::F9),
            Modifiers::default(),
        ));

        assert!(!browser.sidebar_visible());
        assert_eq!(browser.sidebar_layout_width(), 0.0);
        assert_eq!(browser.main_content_width(), 1000.0);
        assert!(!browser.user_config.user_preferences().sidebar_visible);

        drop(browser.toggle_sidebar());
        assert_eq!(browser.sidebar_layout_width(), 220.0);
    }

    /// 拖着侧栏的边只是跟着变宽，松开才记进设置（拖的半路不写盘）。
    #[test]
    fn dragging_the_sidebar_edge_keeps_the_width_only_when_released() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.main_window_width = 1200.0;
        let saved = browser.user_config.sidebar_width;

        drop(browser.update(Message::SidebarWidthDragged(300.0)));
        assert_eq!(browser.sidebar_layout_width(), 300.0);
        assert_eq!(browser.user_config.sidebar_width, saved);

        drop(browser.update(Message::SidebarWidthChosen(280.0)));
        assert_eq!(browser.sidebar_layout_width(), 280.0);
        assert_eq!(browser.user_config.sidebar_width, 280.0);
    }

    /// 悬浮的侧栏两边空着：窗格、落点从空白外面算起，存的是侧栏本身多宽。
    #[test]
    fn a_floating_sidebar_starts_the_content_past_its_margins() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.main_window_width = 1200.0;
        browser.user_config.sidebar_style = SidebarStyle::Floating;
        let margins = 2.0 * rail_margin(SidebarStyle::Floating);

        drop(browser.update(Message::SidebarWidthChosen(300.0)));

        assert_eq!(browser.user_config.sidebar_width, 300.0);
        assert_eq!(browser.sidebar_layout_width(), 300.0 + margins);
        assert_eq!(browser.main_content_width(), 900.0 - margins);
    }
}
