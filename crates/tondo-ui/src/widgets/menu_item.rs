//! 菜单里的一项：名字、图标、快捷键、勾、点了做什么、子菜单，或者一道分隔线。

use std::rc::Rc;

use super::choice::Dot;
use super::icon::Icon;

/// 点了以后做的事。
pub(super) enum Action<S> {
    /// 改应用状态，菜单收起。
    App(Rc<dyn Fn(&mut S)>),
    /// 改应用状态，菜单留着。
    Toggle(Rc<dyn Fn(&mut S)>),
    /// 交回开这个菜单的控件（[`Event::Command`](crate::widget::Event::Command)）：控件自己带的菜单（输入框、能选的字的复制、全选），要做的事
    /// 在控件里，不在应用状态里。
    Owner(u32),
}

// 派生的要 `S: Clone`，应用状态不必能克隆。
impl<S> Clone for Action<S> {
    fn clone(&self) -> Self {
        match self {
            Self::App(action) => Self::App(Rc::clone(action)),
            Self::Toggle(action) => Self::Toggle(Rc::clone(action)),
            Self::Owner(command) => Self::Owner(*command),
        }
    }
}

/// 名字前面的：图标，或者标签自己颜色的小圆点。
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Leading {
    Icon(Icon),
    Dot(Dot),
}

/// 右边的记号：选着的打勾，几样东西里只有一部分是的打横杠。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Check,
    Dash,
}

/// 画出来的样子（比较变没变用）。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Look {
    label: String,
    leading: Option<Leading>,
    mark: Option<Mark>,
    shortcut: Option<String>,
    separator: bool,
    enabled: bool,
    submenu: bool,
}

/// 菜单里的一项。
pub struct MenuItem<S: 'static> {
    pub(super) label: String,
    pub(super) leading: Option<Leading>,
    pub(super) mark: Option<Mark>,
    pub(super) shortcut: Option<String>,
    pub(super) action: Option<Action<S>>,
    pub(super) submenu: Vec<MenuItem<S>>,
    pub(super) separator: bool,
}

impl<S: 'static> Clone for MenuItem<S> {
    fn clone(&self) -> Self {
        Self {
            label: self.label.clone(),
            leading: self.leading.clone(),
            mark: self.mark,
            shortcut: self.shortcut.clone(),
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
        leading: None,
        mark: None,
        shortcut: None,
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
        self.leading = Some(Leading::Icon(icon));
        self
    }

    /// 图标那一格里放一个标签颜色的小圆点。
    pub fn dot(mut self, dot: Dot) -> Self {
        self.leading = Some(Leading::Dot(dot));
        self
    }

    /// 右边打一个勾（下拉框里选中的那项、开着的选项）。
    pub fn checked(mut self, checked: bool) -> Self {
        self.mark = checked.then_some(Mark::Check);
        self
    }

    /// 右边打一道横杠：选中的几样东西里只有一部分是。
    pub fn mixed(mut self) -> Self {
        self.mark = Some(Mark::Dash);
        self
    }

    /// 右边淡淡地写上做同一件事的快捷键。
    pub fn shortcut(mut self, keys: impl Into<String>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// 点了做的事，做完菜单收起。有子菜单的一行也可以有：点它做这件事，指针停上去打开子菜单。
    pub fn on_press(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.action = Some(Action::App(Rc::new(action)));
        self
    }

    /// 点了勾上、去掉：菜单留着，可以接着点别的。
    pub fn on_toggle(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.action = Some(Action::Toggle(Rc::new(action)));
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

    pub(super) fn look(&self) -> Look {
        Look {
            label: self.label.clone(),
            leading: self.leading.clone(),
            mark: self.mark,
            shortcut: self.shortcut.clone(),
            separator: self.separator,
            enabled: self.enabled(),
            submenu: !self.submenu.is_empty(),
        }
    }
}
