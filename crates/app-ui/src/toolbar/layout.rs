//! 上下两条工具栏各摆哪些项、分不分两行。不变量只在这里守：除分隔、弹性空白外每项两条合计
//! 最多一次；有第二行时两行都不空。读配置是唯一外部入口，改布局的操作也都在这里。

use crate::actions::ActionId;
use crate::shortcuts::{ShortcutAction, ShortcutTarget};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ToolbarItem {
    /// 能绑键的东西（内置命令、自定义动作）放上来就是按钮，按下和按它的快捷键一样。
    Button(ShortcutTarget),
    AddressBar,
    SearchBox,
    /// 选中统计（带隐藏文件开关）。
    SelectionSummary,
    /// 字母层等键盘状态；平时空着不占地方。
    KeyboardStatus,
    /// 终端抽屉开关：显示 / 收起终端，标签里的 shell 留着。和「切换终端」命令（开着时彻底关掉）
    /// 是两回事，用户 2026-12-06 定按钮只收起。
    TerminalDrawer,
    /// LocalSend 入口：点开窗口；拖上来的文件进待发列表。
    LocalSend,
    /// 一台收藏的设备（指纹）：点开窗口；拖上来的文件直接发给它。收藏删了就不显示。
    LocalSendDevice(String),
    /// 把相邻的按钮断成两组，本身不占宽度。
    Separator,
    FlexibleSpace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolbarBar {
    Top,
    Bottom,
}

/// 一条栏里的第几行。每条最多两行（用户 2026-12-07 定）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ToolbarRow {
    #[default]
    First,
    Second,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolbarLayout {
    top: BarItems,
    bottom: BarItems,
}

/// 一条栏的项按顺序排；有第二行时 `second_row` 是它从第几项开始（`0 < start < len`）。项用
/// 这一份顺序里的下标认，拖动、「»」、滑动都按它，分不分行不影响。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct BarItems {
    items: Vec<ToolbarItem>,
    second_row: Option<usize>,
}

impl BarItems {
    fn single(items: Vec<ToolbarItem>) -> Self {
        Self {
            items,
            second_row: None,
        }
    }

    /// 第一行读空了（名字都不认识）时第二行就是第一行。
    fn from_rows([first, second]: [Vec<ToolbarItem>; 2]) -> Self {
        let start = first.len();
        let mut items = first;
        items.extend(second);
        let mut bar = Self {
            items,
            second_row: Some(start),
        };
        bar.drop_empty_row();
        bar
    }

    fn insert(&mut self, row: ToolbarRow, index: usize, item: ToolbarItem) {
        let len = self.items.len();
        match (row, self.second_row) {
            (ToolbarRow::First, None) => self.items.insert(index.min(len), item),
            (ToolbarRow::First, Some(start)) => {
                self.items.insert(index.min(start), item);
                self.second_row = Some(start + 1);
            }
            // 放进还没有的第二行：接在最后，从它开始是第二行。第一行空着时它就是第一行。
            (ToolbarRow::Second, None) => {
                self.second_row = (len > 0).then_some(len);
                self.items.push(item);
            }
            (ToolbarRow::Second, Some(start)) => {
                self.items.insert(index.clamp(start, len), item);
            }
        }
    }

    fn remove(&mut self, index: usize) -> Option<ToolbarItem> {
        if index >= self.items.len() {
            return None;
        }
        let item = self.items.remove(index);
        if let Some(start) = self.second_row.as_mut() {
            if index < *start {
                *start -= 1;
            }
        }
        self.drop_empty_row();
        Some(item)
    }

    /// 一行拿空了就只剩一行。
    fn drop_empty_row(&mut self) {
        self.second_row = self
            .second_row
            .filter(|start| *start > 0 && *start < self.items.len());
    }
}

/// 界面元素的存储名。按钮用快捷键设置里同一个名字：内置命令是 `ShortcutAction` 的配置名，
/// 动作是 `ActionId` 的配置名（带 `action:` / `servicemenu:` 前缀），收藏设备带
/// `local_send_device:` 前缀；几种不重名（`storage_names_never_collide`）。
const ELEMENT_NAMES: [(ToolbarItem, &str); 8] = [
    (ToolbarItem::AddressBar, "address_bar"),
    (ToolbarItem::SearchBox, "search_box"),
    (ToolbarItem::SelectionSummary, "selection_summary"),
    (ToolbarItem::KeyboardStatus, "keyboard_status"),
    (ToolbarItem::TerminalDrawer, "terminal_drawer"),
    (ToolbarItem::LocalSend, "local_send"),
    (ToolbarItem::Separator, "separator"),
    (ToolbarItem::FlexibleSpace, "flexible_space"),
];

const LOCAL_SEND_DEVICE_PREFIX: &str = "local_send_device:";

impl ToolbarItem {
    /// 两个一样的按钮没有用处，还让「移除哪一个」有歧义；空白和分隔是排版用的，可以有多个。
    pub(crate) fn repeatable(&self) -> bool {
        matches!(self, Self::Separator | Self::FlexibleSpace)
    }

    pub(crate) fn storage_name(&self) -> String {
        match self {
            Self::Button(ShortcutTarget::Builtin(action)) => action.config_key().to_owned(),
            Self::Button(ShortcutTarget::Action(id)) => id.config_key(),
            Self::LocalSendDevice(fingerprint) => {
                format!("{LOCAL_SEND_DEVICE_PREFIX}{fingerprint}")
            }
            element => ELEMENT_NAMES
                .iter()
                .find(|(item, _)| item == element)
                .map(|(_, name)| (*name).to_owned())
                .expect("每个界面元素都有存储名"),
        }
    }

    pub(crate) fn from_storage_name(name: &str) -> Option<Self> {
        let element = ELEMENT_NAMES
            .iter()
            .find(|(_, element_name)| *element_name == name)
            .map(|(item, _)| item.clone());
        let device = || {
            name.strip_prefix(LOCAL_SEND_DEVICE_PREFIX)
                .map(|fingerprint| Self::LocalSendDevice(fingerprint.to_owned()))
        };
        element.or_else(device).or_else(|| {
            ActionId::from_config_key(name)
                .map(ShortcutTarget::Action)
                .or_else(|| ShortcutAction::from_config_key(name).map(ShortcutTarget::Builtin))
                .map(Self::Button)
        })
    }
}

impl Default for ToolbarLayout {
    /// 和自定义之前写死的工具栏、底部窄条一样。
    fn default() -> Self {
        use ShortcutAction as A;
        use ToolbarItem::FlexibleSpace;
        let command = |action| ToolbarItem::Button(ShortcutTarget::Builtin(action));
        Self {
            top: BarItems::single(vec![
                command(A::NavigateBack),
                command(A::NavigateForward),
                command(A::NavigateUp),
                ToolbarItem::AddressBar,
                ToolbarItem::SearchBox,
                FlexibleSpace,
                command(A::ColumnsView),
                command(A::ListView),
                command(A::IconsView),
                command(A::GalleryView),
                ToolbarItem::Separator,
                command(A::ToggleRightDock),
            ]),
            bottom: BarItems::single(vec![
                ToolbarItem::SelectionSummary,
                ToolbarItem::KeyboardStatus,
                FlexibleSpace,
                ToolbarItem::TerminalDrawer,
            ]),
        }
    }
}

impl ToolbarLayout {
    /// 这条栏的项，两行按顺序接在一起。
    pub(crate) fn items(&self, bar: ToolbarBar) -> &[ToolbarItem] {
        &self.bar(bar).items
    }

    /// 有第二行时它从第几项开始。
    pub(crate) fn second_row(&self, bar: ToolbarBar) -> Option<usize> {
        self.bar(bar).second_row
    }

    pub(crate) fn contains(&self, item: &ToolbarItem) -> bool {
        self.top.items.contains(item) || self.bottom.items.contains(item)
    }

    /// 从存储名读回（每条栏两行各一份，第二行空着就是一行）；不认识的名字和重复的项丢掉
    /// （先出现的留下），第二个值说明有没有丢。
    pub(crate) fn from_storage_names(top: [&[String]; 2], bottom: [&[String]; 2]) -> (Self, bool) {
        let mut layout = Self {
            top: BarItems::default(),
            bottom: BarItems::default(),
        };
        let mut dropped = false;
        for (bar, names) in [(ToolbarBar::Top, top), (ToolbarBar::Bottom, bottom)] {
            let mut rows: [Vec<ToolbarItem>; 2] = Default::default();
            for (row, names) in names.into_iter().enumerate() {
                for name in names {
                    match ToolbarItem::from_storage_name(name) {
                        Some(item)
                            if item.repeatable()
                                || !(layout.contains(&item)
                                    || rows.iter().any(|placed| placed.contains(&item))) =>
                        {
                            rows[row].push(item);
                        }
                        _ => dropped = true,
                    }
                }
            }
            *layout.bar_mut(bar) = BarItems::from_rows(rows);
        }
        (layout, dropped)
    }

    /// 把 `item` 插到 `bar` 的 `row` 行、整条第 `index` 个位置（超出这一行就放它的头或尾）。
    /// 不能重复的项已经在某条栏里时先从那里拿掉，`index` 按拿掉之后的序列算——和拖动时栏里
    /// 已经不画它的样子一致。放进还没有的第二行就有了第二行。
    pub(crate) fn insert(
        &mut self,
        item: ToolbarItem,
        bar: ToolbarBar,
        row: ToolbarRow,
        index: usize,
    ) {
        if !item.repeatable() {
            for placed_bar in [ToolbarBar::Top, ToolbarBar::Bottom] {
                while let Some(at) = self
                    .items(placed_bar)
                    .iter()
                    .position(|placed| *placed == item)
                {
                    self.bar_mut(placed_bar).remove(at);
                }
            }
        }
        self.bar_mut(bar).insert(row, index, item);
    }

    /// 一行拿空了就只剩一行。
    pub(crate) fn remove(&mut self, bar: ToolbarBar, index: usize) -> Option<ToolbarItem> {
        self.bar_mut(bar).remove(index)
    }

    /// 两行各自的存储名；只有一行时第二份是空的。
    pub(crate) fn storage_names(&self, bar: ToolbarBar) -> [Vec<String>; 2] {
        let items = self.items(bar);
        let start = self.second_row(bar).unwrap_or(items.len());
        let names = |items: &[ToolbarItem]| items.iter().map(ToolbarItem::storage_name).collect();
        [names(&items[..start]), names(&items[start..])]
    }

    fn bar(&self, bar: ToolbarBar) -> &BarItems {
        match bar {
            ToolbarBar::Top => &self.top,
            ToolbarBar::Bottom => &self.bottom,
        }
    }

    fn bar_mut(&mut self, bar: ToolbarBar) -> &mut BarItems {
        match bar {
            ToolbarBar::Top => &mut self.top,
            ToolbarBar::Bottom => &mut self.bottom,
        }
    }
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
