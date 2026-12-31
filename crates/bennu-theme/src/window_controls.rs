//! 窗口 chrome 域模型：窗口控件摆放/可见性/侧别偏好、侧栏样式、透明度与窗框状态。主程序与
//! portal 的所有窗口经 `window_shell` 同源消费。

use std::collections::HashSet;

use bennu_localization::tr;
use tondo::Backdrop;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowControlKind {
    Minimize,
    MaximizeRestore,
    Close,
}

impl WindowControlKind {
    pub(crate) const ALL: [Self; 3] = [Self::Minimize, Self::MaximizeRestore, Self::Close];

    pub fn label(self) -> String {
        match self {
            Self::Minimize => tr!("Minimize"),
            Self::MaximizeRestore => tr!("Maximize / Restore"),
            Self::Close => tr!("Close"),
        }
    }

    pub fn config_value(self) -> &'static str {
        match self {
            Self::Minimize => "minimize",
            Self::MaximizeRestore => "maximize_restore",
            Self::Close => "close",
        }
    }

    pub fn from_config_value(value: &str) -> Option<Self> {
        match value {
            "minimize" => Some(Self::Minimize),
            "maximize_restore" => Some(Self::MaximizeRestore),
            "close" => Some(Self::Close),
            _ => None,
        }
    }
}

/// 带侧栏的窗口（主窗口、设置、属性、文件选择对话框）里侧栏的样子。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarStyle {
    /// 贴着窗口左边从顶到底平铺，和内容区之间一条细线。
    #[default]
    Embedded,
    /// 四周和窗口边缘留空的圆角卡片。
    Floating,
}

impl SidebarStyle {
    pub const ALL: [Self; 2] = [Self::Embedded, Self::Floating];

    pub fn label(self) -> String {
        match self {
            Self::Embedded => tr!("Embedded"),
            Self::Floating => tr!("Floating"),
        }
    }

    pub const fn config_value(self) -> &'static str {
        match self {
            Self::Embedded => "embedded",
            Self::Floating => "floating",
        }
    }

    pub fn from_config_value(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|style| style.config_value() == value)
    }
}

/// 窗口底看得见后面百分之几；放文件的那张纸按比例少透一些。所有窗口一样。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowTransparency(u8);

impl WindowTransparency {
    /// 再透，后面是一片白时深色配色的字怎么调亮都看不清。
    pub const MAX_PERCENT: u8 = 30;

    pub fn from_percent(percent: u8) -> Option<Self> {
        (percent <= Self::MAX_PERCENT).then_some(Self(percent))
    }

    pub const fn percent(self) -> u8 {
        self.0
    }

    /// 透几成，0..=1。
    pub fn amount(self) -> f32 {
        f32::from(self.0) / 100.0
    }

    /// 一点不透时按不透明的窗口开：合成器不用白白模糊后面，被挡住的也不用画。
    pub const fn backdrop(self) -> Backdrop {
        match self.0 {
            0 => Backdrop::Opaque,
            _ => Backdrop::Blurred,
        }
    }
}

impl Default for WindowTransparency {
    fn default() -> Self {
        Self(18)
    }
}

/// 圆角是设计好的百分之几：100 照常，0 全是直角。窗口、浮层、按钮、选中的底一起变，本来就是圆的（圆钮、单选）不变。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CornerRoundness(u8);

impl CornerRoundness {
    /// 再大就要把靠着角的内容切掉。
    pub const MAX_PERCENT: u8 = 100;

    pub fn from_percent(percent: u8) -> Option<Self> {
        (percent <= Self::MAX_PERCENT).then_some(Self(percent))
    }

    pub const fn percent(self) -> u8 {
        self.0
    }

    /// 几成，0..=1。
    pub fn amount(self) -> f32 {
        f32::from(self.0) / 100.0
    }
}

impl Default for CornerRoundness {
    fn default() -> Self {
        Self(Self::MAX_PERCENT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowControlSide {
    Left,
    Right,
}

impl WindowControlSide {
    pub(crate) const ALL: [Self; 2] = [Self::Left, Self::Right];

    pub fn config_value(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn from_config_value(value: &str) -> Option<Self> {
        match value {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowControlVisibility {
    Visible,
    Hidden,
}

impl WindowControlVisibility {
    pub fn is_visible(self) -> bool {
        self == Self::Visible
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Visible => Self::Hidden,
            Self::Hidden => Self::Visible,
        }
    }
}

impl From<bool> for WindowControlVisibility {
    fn from(visible: bool) -> Self {
        if visible {
            Self::Visible
        } else {
            Self::Hidden
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowControlPlacement {
    kind: WindowControlKind,
    side: WindowControlSide,
    visibility: WindowControlVisibility,
}

impl WindowControlPlacement {
    pub fn new(
        kind: WindowControlKind,
        side: WindowControlSide,
        visibility: WindowControlVisibility,
    ) -> Self {
        Self {
            kind,
            side,
            visibility: normalized_visibility(kind, visibility),
        }
    }

    pub fn kind(self) -> WindowControlKind {
        self.kind
    }

    pub fn side(self) -> WindowControlSide {
        self.side
    }

    pub fn visibility(self) -> WindowControlVisibility {
        self.visibility
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowControlsConfig {
    placements: Vec<WindowControlPlacement>,
}

impl WindowControlsConfig {
    pub fn from_partial_placements(placements: Vec<WindowControlPlacement>) -> Self {
        let mut seen = HashSet::with_capacity(WindowControlKind::ALL.len());
        let mut normalized = Vec::with_capacity(WindowControlKind::ALL.len());
        for placement in placements {
            if seen.insert(placement.kind) {
                normalized.push(WindowControlPlacement::new(
                    placement.kind,
                    placement.side,
                    placement.visibility,
                ));
            }
        }
        for kind in WindowControlKind::ALL {
            if seen.insert(kind) {
                normalized.push(default_placement(kind));
            }
        }
        Self {
            placements: normalized,
        }
    }

    pub fn placements(&self) -> &[WindowControlPlacement] {
        &self.placements
    }

    pub fn placements_on(
        &self,
        side: WindowControlSide,
    ) -> impl Iterator<Item = WindowControlPlacement> + '_ {
        self.placements
            .iter()
            .copied()
            .filter(move |placement| placement.side == side)
    }

    /// 放在 `side` 这边、没藏起来的，按先后。
    pub fn shown_on(
        &self,
        side: WindowControlSide,
    ) -> impl Iterator<Item = WindowControlKind> + '_ {
        self.placements_on(side)
            .filter(|placement| placement.visibility.is_visible())
            .map(WindowControlPlacement::kind)
    }

    pub fn placement(&self, kind: WindowControlKind) -> WindowControlPlacement {
        self.placements
            .iter()
            .copied()
            .find(|placement| placement.kind == kind)
            .expect("normalized window controls contain every kind")
    }

    pub fn set_visibility(
        &mut self,
        kind: WindowControlKind,
        visibility: WindowControlVisibility,
    ) -> bool {
        let normalized = normalized_visibility(kind, visibility);
        let placement = self
            .placements
            .iter_mut()
            .find(|placement| placement.kind == kind)
            .expect("normalized window controls contain every kind");
        if placement.visibility == normalized {
            return false;
        }
        placement.visibility = normalized;
        true
    }

    /// 把 `kind` 放到 `side`，排在这一边的 `before` 前面；`None` 排在这一边最后。两边各自的顺序真变了才返回
    /// true（只有这时才要存）。
    pub fn place(
        &mut self,
        kind: WindowControlKind,
        side: WindowControlSide,
        before: Option<WindowControlKind>,
    ) -> bool {
        let arranged = |config: &Self| {
            WindowControlSide::ALL.map(|side| {
                config
                    .placements_on(side)
                    .map(WindowControlPlacement::kind)
                    .collect::<Vec<_>>()
            })
        };
        let previous = arranged(self);
        let index = self
            .placements
            .iter()
            .position(|placement| placement.kind == kind)
            .expect("normalized window controls contain every kind");
        let mut placement = self.placements.remove(index);
        placement.side = side;
        // 两边共用一个数组，一边里的先后就是数组里的先后：排在 `before` 前面就插在它前面，排最后就放数组末尾。
        let at = before
            .and_then(|before| {
                self.placements
                    .iter()
                    .position(|each| each.kind == before && each.side == side)
            })
            .unwrap_or(self.placements.len());
        self.placements.insert(at, placement);
        arranged(self) != previous
    }

    pub fn reset(&mut self) -> bool {
        let default = Self::default();
        if *self == default {
            return false;
        }
        *self = default;
        true
    }
}

impl Default for WindowControlsConfig {
    fn default() -> Self {
        Self {
            placements: WindowControlKind::ALL
                .into_iter()
                .map(default_placement)
                .collect(),
        }
    }
}

fn default_placement(kind: WindowControlKind) -> WindowControlPlacement {
    WindowControlPlacement::new(
        kind,
        WindowControlSide::Right,
        WindowControlVisibility::Visible,
    )
}

fn normalized_visibility(
    kind: WindowControlKind,
    visibility: WindowControlVisibility,
) -> WindowControlVisibility {
    if kind == WindowControlKind::Close {
        WindowControlVisibility::Visible
    } else {
        visibility
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds_on(config: &WindowControlsConfig, side: WindowControlSide) -> Vec<WindowControlKind> {
        config
            .placements_on(side)
            .map(WindowControlPlacement::kind)
            .collect()
    }

    #[test]
    fn default_puts_every_control_on_the_right_in_standard_order() {
        let config = WindowControlsConfig::default();

        assert!(kinds_on(&config, WindowControlSide::Left).is_empty());
        assert_eq!(
            kinds_on(&config, WindowControlSide::Right),
            WindowControlKind::ALL
        );
        assert!(config
            .placements()
            .iter()
            .all(|placement| placement.visibility().is_visible()));
    }

    #[test]
    fn partial_placements_drop_duplicates_fill_missing_and_keep_close_visible() {
        let config = WindowControlsConfig::from_partial_placements(vec![
            WindowControlPlacement::new(
                WindowControlKind::Close,
                WindowControlSide::Left,
                WindowControlVisibility::Hidden,
            ),
            WindowControlPlacement::new(
                WindowControlKind::Close,
                WindowControlSide::Right,
                WindowControlVisibility::Visible,
            ),
            WindowControlPlacement::new(
                WindowControlKind::Minimize,
                WindowControlSide::Left,
                WindowControlVisibility::Hidden,
            ),
        ]);

        assert_eq!(config.placements().len(), 3);
        assert_eq!(
            config.placement(WindowControlKind::Close).side(),
            WindowControlSide::Left
        );
        assert!(config
            .placement(WindowControlKind::Close)
            .visibility()
            .is_visible());
        assert_eq!(
            config.placement(WindowControlKind::MaximizeRestore).side(),
            WindowControlSide::Right
        );
    }

    #[test]
    fn placing_on_the_other_side_without_a_neighbour_puts_it_last_there() {
        let mut config = WindowControlsConfig::default();

        assert!(config.place(
            WindowControlKind::MaximizeRestore,
            WindowControlSide::Left,
            None
        ));
        assert!(config.place(WindowControlKind::Minimize, WindowControlSide::Left, None));

        assert_eq!(
            kinds_on(&config, WindowControlSide::Left),
            vec![
                WindowControlKind::MaximizeRestore,
                WindowControlKind::Minimize,
            ]
        );
        assert_eq!(
            kinds_on(&config, WindowControlSide::Right),
            vec![WindowControlKind::Close]
        );
    }

    #[test]
    fn placing_before_a_control_puts_it_right_in_front_of_it() {
        let mut config = WindowControlsConfig::default();

        assert!(config.place(
            WindowControlKind::Close,
            WindowControlSide::Right,
            Some(WindowControlKind::Minimize)
        ));
        assert_eq!(
            kinds_on(&config, WindowControlSide::Right),
            vec![
                WindowControlKind::Close,
                WindowControlKind::Minimize,
                WindowControlKind::MaximizeRestore,
            ]
        );

        // 换到另一边、插在那边一个的前面。
        assert!(config.place(WindowControlKind::Close, WindowControlSide::Left, None));
        assert!(config.place(
            WindowControlKind::MaximizeRestore,
            WindowControlSide::Left,
            Some(WindowControlKind::Close)
        ));
        assert_eq!(
            kinds_on(&config, WindowControlSide::Left),
            vec![WindowControlKind::MaximizeRestore, WindowControlKind::Close]
        );
        assert_eq!(
            kinds_on(&config, WindowControlSide::Right),
            vec![WindowControlKind::Minimize]
        );
    }

    #[test]
    fn placing_where_it_already_is_reports_false() {
        // 两边交错着存的 [Close(L), Min(R), Max(R)]：Close 放到左边最后，数组里挪到了末尾，两边的先后都没变。
        let mut config = WindowControlsConfig::from_partial_placements(vec![
            WindowControlPlacement::new(
                WindowControlKind::Close,
                WindowControlSide::Left,
                WindowControlVisibility::Visible,
            ),
            WindowControlPlacement::new(
                WindowControlKind::Minimize,
                WindowControlSide::Right,
                WindowControlVisibility::Visible,
            ),
            WindowControlPlacement::new(
                WindowControlKind::MaximizeRestore,
                WindowControlSide::Right,
                WindowControlVisibility::Visible,
            ),
        ]);

        assert!(!config.place(WindowControlKind::Close, WindowControlSide::Left, None));
        assert!(!config.place(
            WindowControlKind::Minimize,
            WindowControlSide::Right,
            Some(WindowControlKind::MaximizeRestore)
        ));
        assert_eq!(
            kinds_on(&config, WindowControlSide::Right),
            vec![
                WindowControlKind::Minimize,
                WindowControlKind::MaximizeRestore,
            ]
        );
    }

    #[test]
    fn a_hidden_control_keeps_its_place_while_others_move_around_it() {
        let mut config = WindowControlsConfig::default();
        assert!(config.set_visibility(WindowControlKind::Minimize, WindowControlVisibility::Hidden));

        // 预览里看得见的只有最大化、关闭：关闭拖到最大化前面，藏着的最小化还在最前面。
        assert!(config.place(
            WindowControlKind::Close,
            WindowControlSide::Right,
            Some(WindowControlKind::MaximizeRestore)
        ));
        assert_eq!(
            kinds_on(&config, WindowControlSide::Right),
            vec![
                WindowControlKind::Minimize,
                WindowControlKind::Close,
                WindowControlKind::MaximizeRestore,
            ]
        );
    }

    #[test]
    fn close_visibility_cannot_be_hidden() {
        let mut config = WindowControlsConfig::default();

        assert!(!config.set_visibility(WindowControlKind::Close, WindowControlVisibility::Hidden));
        assert!(config
            .placement(WindowControlKind::Close)
            .visibility()
            .is_visible());
    }
}
