//! 主窗口每次 `update` 完从自己的状态里取一份，克隆过去（界面线程拿不到主窗口的状态）。开着的窗口才有自己那一份，
//! 一个都没开时没有快照（也不取深浅这些共用的）；和上一份一样就不交，界面线程不醒。

use std::sync::Arc;

use bennu_theme::window_controls::SidebarStyle;
use desktop_linux::IconTheme;

use super::app::SideWindow;
use super::local_send::LocalSendSnapshot;
use super::properties::PropertiesSnapshot;
use super::send_to_phone::SendToPhoneSnapshot;
use super::settings::SettingsSnapshot;
use crate::app::{FileBrowser, IconPicker};
use crate::model::{WindowControlKind, WindowControlSide};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WindowsSnapshot {
    /// 深色：跟着 Bennu 的深浅设置（跟随系统时跟系统）。
    pub(super) dark: bool,
    /// 用户选的配色铺开成的 Tondo 配色（[`crate::tondo_theme`]），和主窗口一样。
    pub(super) theme: tondo_ui::Theme,
    /// 系统的图标主题；用不着、还没读到时没有。
    pub(super) icon_theme: Option<Arc<IconTheme>>,
    /// 跟着「界面字号」整体放大几倍，和主窗口一样。
    pub(super) zoom: f32,
    /// 窗口图标（没装的程序、X11 上用），跟着界面深浅换，和主窗口一样。
    pub(super) icon: Option<tondo::Image>,
    /// 主窗口导出的句柄：窗口都挂在它下面，合成器把它们当对话框浮在主窗口上，不和它并排平铺。主窗口还没导出
    /// （合成器不支持导出）时没有，窗口是独立的顶层窗口。
    pub(super) parent: Option<tondo::Parent>,
    /// 关闭按钮放哪边：各窗口顶上的关闭跟着「窗口控制」放。
    pub(super) close_side: WindowControlSide,
    pub(super) sidebar_style: SidebarStyle,
    pub(super) backdrop: tondo::Backdrop,
    pub(super) rendering: tondo_ui::Rendering,
    pub(super) settings: Option<SettingsSnapshot>,
    pub(super) properties: Option<PropertiesSnapshot>,
    pub(super) icon_picker: Option<IconPicker>,
    pub(super) local_send: Option<LocalSendSnapshot>,
    pub(super) send_to_phone: Option<SendToPhoneSnapshot>,
}

impl WindowsSnapshot {
    /// 一个窗口都没开时没有：主窗口丢掉界面线程。
    pub(crate) fn of(browser: &FileBrowser) -> Option<Self> {
        let settings = browser
            .settings_window
            .as_ref()
            .map(|window| SettingsSnapshot::of(browser, window));
        let properties = PropertiesSnapshot::of(browser);
        // 它在属性窗口的状态里，属性窗口没了它也没了。
        let icon_picker = browser
            .properties
            .as_ref()
            .and_then(|properties| properties.icon_picker.clone());
        let local_send = LocalSendSnapshot::of(browser);
        let send_to_phone = SendToPhoneSnapshot::of(browser);
        if settings.is_none()
            && properties.is_none()
            && local_send.is_none()
            && send_to_phone.is_none()
        {
            return None;
        }
        Some(Self {
            dark: browser.is_dark(),
            theme: crate::tondo_theme::of(browser),
            icon_theme: browser.icon_theme_in_use().cloned(),
            zoom: browser.interface_scale(),
            icon: browser.window_icon(),
            parent: browser.main_window_export.clone(),
            close_side: browser
                .user_config()
                .window_controls
                .placement(WindowControlKind::Close)
                .side(),
            sidebar_style: browser.user_config().sidebar_style,
            backdrop: browser.user_config().window_transparency.backdrop(),
            rendering: browser.interface_rendering(),
            settings,
            properties,
            icon_picker,
            local_send,
            send_to_phone,
        })
    }

    /// 开着哪些窗口：主窗口这边哪份状态在，哪个窗口就开着。
    pub(crate) fn open_windows(&self) -> Vec<SideWindow> {
        [
            (SideWindow::Settings, self.settings.is_some()),
            (SideWindow::Properties, self.properties.is_some()),
            (SideWindow::IconPicker, self.icon_picker.is_some()),
            (SideWindow::LocalSend, self.local_send.is_some()),
            (SideWindow::SendToPhone, self.send_to_phone.is_some()),
        ]
        .into_iter()
        .filter_map(|(window, open)| open.then_some(window))
        .collect()
    }
}
