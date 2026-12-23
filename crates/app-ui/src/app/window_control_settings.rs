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
mod window_style_tests {
    use super::*;
    use bennu_theme::window_controls::{SidebarStyle, WindowTransparency};
    use tondo::Backdrop;

    #[test]
    fn choosing_a_sidebar_style_saves_only_a_real_change() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

        drop(browser.select_sidebar_style(SidebarStyle::Embedded));
        assert!(!browser.user_preferences_save_in_flight);

        drop(browser.select_sidebar_style(SidebarStyle::Floating));
        assert_eq!(browser.user_config.sidebar_style, SidebarStyle::Floating);
        assert!(browser.user_preferences_save_in_flight);
    }

    /// 拖着滑杆时窗口马上按新的透明度画，松手才写盘；拖到头不透时窗口整个不透明，不再请合成器模糊后面。
    #[test]
    fn a_dragged_transparency_shows_at_once_and_is_saved_when_let_go() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let window = |browser: &FileBrowser| {
            let palette = crate::tondo_theme::of(browser).palette;
            let backdrop = browser.user_config.window_transparency.backdrop();
            (backdrop, palette.grounds(backdrop).window.a)
        };
        assert_eq!(window(&browser), (Backdrop::Blurred, 0.82));

        for (percent, shown) in [(30, (Backdrop::Blurred, 0.7)), (0, (Backdrop::Opaque, 1.0))] {
            let dragged = WindowTransparency::from_percent(percent).expect("在范围里");
            drop(browser.update(Message::WindowTransparencyChanged(dragged)));
            assert_eq!(window(&browser), shown);
            assert!(!browser.user_preferences_save_in_flight);
        }

        drop(browser.update(Message::WindowTransparencySettled));
        assert!(browser.user_preferences_save_in_flight);
    }
}
