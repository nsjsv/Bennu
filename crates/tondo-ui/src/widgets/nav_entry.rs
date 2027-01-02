//! 侧栏的一项是什么：名字、图标（或一簇颜色点）、现在怎么样。

use std::rc::Rc;

use super::super::choice::Dot;
use super::super::icon::Icon;
use super::Fold;
use crate::element::Element;

/// 侧栏的一项（[`super::Nav::section`]）；没别的要说时直接写 `(名字, 图标, 值)`。
pub struct NavEntry<S: 'static, T> {
    pub(super) label: String,
    pub(super) mark: NavMark,
    /// 代替 `mark` 的一样；交给树以后就空了。
    pub(super) picture: Option<Element<S>>,
    pub(super) value: T,
    pub(super) depth: usize,
    pub(super) presence: Presence,
    pub(super) hint: Option<String>,
    pub(super) picked: bool,
    pub(super) fixed: bool,
    pub(super) fold: Option<Fold<S>>,
    /// 名字右边的一样；交给树以后就空了。
    pub(super) aside: Option<Element<S>>,
}

/// 名字前面画什么。
#[derive(Clone, PartialEq)]
pub enum NavMark {
    Icon(Icon),
    /// 交叠成一簇的颜色点（标签）。
    Dots(Vec<Dot>),
    /// 空着，名字照样和别的对齐：挂在上面有图标的那一项底下的（搜到的一条条）。
    Blank,
}

impl From<Icon> for NavMark {
    fn from(icon: Icon) -> Self {
        Self::Icon(icon)
    }
}

/// 这一项现在在不在：设备、网络连接有没有挂上。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presence {
    #[default]
    Here,
    /// 没挂上：整项画淡，点了才去挂。
    Away,
    /// 正在挂上、卸下：图标换成转圈。
    Busy,
}

/// `nav_entry("U 盘", Icon::Usb, id).presence(Presence::Away).hint("未挂载 · 64 GB")`。
pub fn nav_entry<S: 'static, T>(
    label: impl Into<String>,
    mark: impl Into<NavMark>,
    value: T,
) -> NavEntry<S, T> {
    NavEntry {
        label: label.into(),
        mark: mark.into(),
        picture: None,
        value,
        depth: 0,
        presence: Presence::Here,
        hint: None,
        picked: false,
        fixed: false,
        fold: None,
        aside: None,
    }
}

impl<S: 'static, T> NavEntry<S, T> {
    /// 在第几层（标签下面的标签）：往里缩几格，拖着时跟着它上面那一层走。
    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    pub fn presence(mut self, presence: Presence) -> Self {
        self.presence = presence;
        self
    }

    /// 指针停在上面时浮出来的说明。
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// 选中的那一项之外也算选着的（搜索同时用着几个标签）：垫着一样的底。
    pub fn picked(mut self, picked: bool) -> Self {
        self.picked = picked;
        self
    }

    /// 不跟别的项换先后：自己拖不起来，别的也拖不过它（「所有标签」那一行）。
    pub fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }

    /// 它下面还有几层，`open` 是展开着：指针停在这一项上时右边淡出一个箭头，点了展开、收起。列不列下面那几层由应用定。
    pub fn folds(mut self, open: bool, on_toggle: impl Fn(&mut S) + 'static) -> Self {
        self.fold = Some(Fold {
            open,
            on_toggle: Rc::new(on_toggle),
        });
        self
    }

    /// 图标那一格放应用自己画的（文件夹换成的图标），`sizes::ICON` 见方；忙着时照样换成转圈。
    pub fn picture(mut self, picture: impl Into<Element<S>>) -> Self {
        self.picture = Some(picture.into());
        self
    }

    /// 最右边放一样小东西（几个文件）；箭头出来时让给箭头。
    pub fn aside(mut self, aside: impl Into<Element<S>>) -> Self {
        self.aside = Some(aside.into());
        self
    }
}

impl<S: 'static, T, L: Into<String>> From<(L, Icon, T)> for NavEntry<S, T> {
    fn from((label, icon, value): (L, Icon, T)) -> Self {
        nav_entry(label, icon, value)
    }
}
