//! 菜单里的一项：名字、图标、快捷键、勾、点了做什么、子菜单，或者一道分隔线、一排圆点、一排横按钮。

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

/// 菜单里一排圆点（[`menu_dots`]）中的一个。
pub struct MenuDot<S: 'static> {
    pub(super) dot: Dot,
    pub(super) name: String,
    pub(super) mark: Option<Mark>,
    pub(super) action: Rc<dyn Fn(&mut S)>,
}

impl<S: 'static> Clone for MenuDot<S> {
    fn clone(&self) -> Self {
        Self {
            dot: self.dot,
            name: self.name.clone(),
            mark: self.mark,
            action: Rc::clone(&self.action),
        }
    }
}

/// 一个叫 `name` 的圆点，点了做 `action`。
pub fn menu_dot<S: 'static>(
    dot: Dot,
    name: impl Into<String>,
    action: impl Fn(&mut S) + 'static,
) -> MenuDot<S> {
    MenuDot {
        dot,
        name: name.into(),
        mark: None,
        action: Rc::new(action),
    }
}

impl<S: 'static> MenuDot<S> {
    /// 里面打一个勾。
    pub fn checked(mut self, checked: bool) -> Self {
        self.mark = checked.then_some(Mark::Check);
        self
    }

    /// 里面一道横：选中的几样东西里只有一部分是。
    pub fn mixed(mut self) -> Self {
        self.mark = Some(Mark::Dash);
        self
    }

    fn look(&self) -> (Dot, String, Option<Mark>) {
        (self.dot, self.name.clone(), self.mark)
    }
}

/// 菜单里一排横按钮（[`menu_buttons`]）中的一个。
pub struct RowButton<S: 'static> {
    pub(super) icon: Icon,
    pub(super) name: String,
    pub(super) action: Rc<dyn Fn(&mut S)>,
    pub(super) submenu: Vec<MenuItem<S>>,
}

impl<S: 'static> Clone for RowButton<S> {
    fn clone(&self) -> Self {
        Self {
            icon: self.icon.clone(),
            name: self.name.clone(),
            action: Rc::clone(&self.action),
            submenu: self.submenu.clone(),
        }
    }
}

/// 一个叫 `name` 的横按钮，点了做 `action`，做完菜单收起。
pub fn row_button<S: 'static>(
    icon: Icon,
    name: impl Into<String>,
    action: impl Fn(&mut S) + 'static,
) -> RowButton<S> {
    RowButton {
        icon,
        name: name.into(),
        action: Rc::new(action),
        submenu: Vec::new(),
    }
}

impl<S: 'static> RowButton<S> {
    /// 右键（键盘是菜单键、Shift+F10）在它下面展开 `items`；左键照样做自己的事。图标旁边有个小箭头看得出来。
    pub fn submenu(mut self, items: Vec<MenuItem<S>>) -> Self {
        self.submenu = items;
        self
    }

    fn look(&self) -> (Icon, String, bool) {
        (
            self.icon.clone(),
            self.name.clone(),
            !self.submenu.is_empty(),
        )
    }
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
    dots: Vec<(Dot, String, Option<Mark>)>,
    buttons: Vec<(Icon, String, bool)>,
    named: bool,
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
    pub(super) dots: Vec<MenuDot<S>>,
    pub(super) buttons: Vec<RowButton<S>>,
    /// 横按钮的图标下面写不写名字。
    pub(super) named: bool,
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
            dots: self.dots.clone(),
            buttons: self.buttons.clone(),
            named: self.named,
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
        dots: Vec::new(),
        buttons: Vec::new(),
        named: true,
    }
}

/// 一道分隔线。
pub fn separator<S: 'static>() -> MenuItem<S> {
    MenuItem {
        separator: true,
        ..menu_item("")
    }
}

/// 一排圆点，`label` 说这一排是什么；一块菜单最多一排。
pub fn menu_dots<S: 'static>(label: impl Into<String>, dots: Vec<MenuDot<S>>) -> MenuItem<S> {
    MenuItem {
        dots,
        ..menu_item(label)
    }
}

/// 一排横按钮，平分一行；`label` 说这一排是什么（读屏念的）。
pub fn menu_buttons<S: 'static>(
    label: impl Into<String>,
    buttons: Vec<RowButton<S>>,
) -> MenuItem<S> {
    MenuItem {
        buttons,
        ..menu_item(label)
    }
}

impl<S: 'static> MenuItem<S> {
    /// 横按钮的图标下面写不写名字（默认写）。
    pub fn named(mut self, named: bool) -> Self {
        self.named = named;
        self
    }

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
        !self.separator && (self.action.is_some() || !self.submenu.is_empty() || self.cells() > 0)
    }

    /// 这一行排着几格能点的（圆点、横按钮；一行只有一种）；普通的一行是 0。
    pub(super) fn cells(&self) -> usize {
        self.dots.len() + self.buttons.len()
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
            dots: self.dots.iter().map(MenuDot::look).collect(),
            buttons: self.buttons.iter().map(RowButton::look).collect(),
            named: self.named,
        }
    }
}
