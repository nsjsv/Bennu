//! 菜单里的一项：名字、图标、勾、点了做什么、子菜单，或者一道分隔线。

use std::rc::Rc;

use super::icon::Icon;

/// 点了以后做的事。
pub(super) enum Action<S> {
    /// 改应用状态。
    App(Rc<dyn Fn(&mut S)>),
    /// 交回开这个菜单的控件（[`Event::Command`](crate::widget::Event::Command)）：控件自己带的菜单（输入框、能选的字的复制、全选），要做的事
    /// 在控件里，不在应用状态里。
    Owner(u32),
}

// 派生的要 `S: Clone`，应用状态不必能克隆。
impl<S> Clone for Action<S> {
    fn clone(&self) -> Self {
        match self {
            Self::App(action) => Self::App(Rc::clone(action)),
            Self::Owner(command) => Self::Owner(*command),
        }
    }
}

/// 菜单里的一项。
pub struct MenuItem<S: 'static> {
    pub(super) label: String,
    pub(super) icon: Option<Icon>,
    pub(super) checked: bool,
    pub(super) action: Option<Action<S>>,
    pub(super) submenu: Vec<MenuItem<S>>,
    pub(super) separator: bool,
}

impl<S: 'static> Clone for MenuItem<S> {
    fn clone(&self) -> Self {
        Self {
            label: self.label.clone(),
            icon: self.icon.clone(),
            checked: self.checked,
            action: self.action.clone(),
            submenu: self.submenu.clone(),
            separator: self.separator,
        }
    }
}

/// 一项：`menu_item("打开").on_press(|app| …)`。不给 `on_press`、也没有子菜单的是灰的、点不了。
pub fn menu_item<S: 'static>(label: impl Into<String>) -> MenuItem<S> {
    MenuItem {
        label: label.into(),
        icon: None,
        checked: false,
        action: None,
        submenu: Vec::new(),
        separator: false,
    }
}

/// 一道分隔线。
pub fn separator<S: 'static>() -> MenuItem<S> {
    MenuItem {
        separator: true,
        ..menu_item("")
    }
}

impl<S: 'static> MenuItem<S> {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 右边打一个勾（下拉框里选中的那项、开着的选项）。
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.action = Some(Action::App(Rc::new(action)));
        self
    }

    /// 点了交回开菜单的控件：它收到 [`Event::Command`]`(command)`。
    pub(crate) fn command(mut self, command: u32) -> Self {
        self.action = Some(Action::Owner(command));
        self
    }

    pub fn submenu(mut self, items: Vec<MenuItem<S>>) -> Self {
        self.submenu = items;
        self
    }

    pub(super) fn enabled(&self) -> bool {
        !self.separator && (self.action.is_some() || !self.submenu.is_empty())
    }

    /// 画出来的样子（比较变没变用）。
    pub(super) fn look(&self) -> (String, Option<Icon>, bool, bool, bool, bool) {
        (
            self.label.clone(),
            self.icon.clone(),
            self.checked,
            self.separator,
            self.enabled(),
            !self.submenu.is_empty(),
        )
    }
}
