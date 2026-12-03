//! 右键菜单的用户自定义布局:每个菜单一份有序条目列表(项 + 可见性)。
//!
//! 该模块是菜单项顺序与可见性的单一事实来源:菜单渲染(floating_panels)、
//! ContextMenuState 构造边界的空菜单判定、设置页展示与编辑都从这里取数据。

use super::context_menu_items::*;
use crate::model::{FileMenuPlace, FileMenuTargetKind, ListColumnKind, SearchEntryTypePreset};
use crate::network_connections::SidebarNetworkConnectionAction;
use crate::sidebar_devices::SidebarDeviceAction;
use bennu_theme::icons::IconSymbol;
use iced::Point;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContextMenuEntry<I> {
    pub(crate) item: I,
    pub(crate) visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextMenuLayout<I> {
    pub(crate) entries: Vec<ContextMenuEntry<I>>,
}

impl<I: Copy + PartialEq> ContextMenuLayout<I> {
    pub(crate) fn all_visible(items: impl IntoIterator<Item = I>) -> Self {
        Self {
            entries: items
                .into_iter()
                .map(|item| ContextMenuEntry {
                    item,
                    visible: true,
                })
                .collect(),
        }
    }

    /// 从存储字符串还原;未知 id 丢弃、重复 id 去重;存储里没有的项(新版本加的)默认可见,
    /// 插在全集里它前一项的后面,不跑到末尾。
    pub(crate) fn normalized_from_stored(
        stored: &[(String, bool)],
        all: &[I],
        parse: impl Fn(&str) -> Option<I>,
    ) -> Self {
        let mut entries = Vec::new();
        for (id, visible) in stored {
            let Some(item) = parse(id) else {
                continue;
            };
            if entries
                .iter()
                .any(|entry: &ContextMenuEntry<I>| entry.item == item)
            {
                continue;
            }
            entries.push(ContextMenuEntry {
                item,
                visible: *visible,
            });
        }
        for item in all {
            if !entries
                .iter()
                .any(|entry: &ContextMenuEntry<I>| entry.item == *item)
            {
                let index =
                    insertion_index_by_default_order(&entries, all, *item, |entry| entry.item);
                entries.insert(
                    index,
                    ContextMenuEntry {
                        item: *item,
                        visible: true,
                    },
                );
            }
        }
        Self { entries }
    }

    pub(crate) fn to_config_values(
        &self,
        config_value: impl Fn(I) -> &'static str,
    ) -> Vec<(String, bool)> {
        self.entries
            .iter()
            .map(|entry| (config_value(entry.item).to_owned(), entry.visible))
            .collect()
    }

    /// 配置后的有序可见项;eligible 合并运行时条件(仅文件/可用动作等)。
    pub(crate) fn ordered_visible_where(&self, eligible: impl Fn(&I) -> bool) -> Vec<I> {
        self.entries
            .iter()
            .filter(|entry| entry.visible && eligible(&entry.item))
            .map(|entry| entry.item)
            .collect()
    }

    pub(crate) fn toggle(&mut self, index: usize) {
        if let Some(entry) = self.entries.get_mut(index) {
            entry.visible = !entry.visible;
        }
    }

    /// 拖拽换位:把 from 位置的项移动到 to 位置(其余项顺移)。
    pub(crate) fn reordered(&mut self, from: usize, to: usize) {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return;
        }
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
    }
}

/// 全部可配置菜单的布局集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextMenuPreferences {
    pub(crate) file_entry: ContextMenuLayout<FileAreaMenuItem>,
    pub(crate) file_blank: ContextMenuLayout<FileAreaMenuItem>,
    pub(crate) trash: ContextMenuLayout<TrashMenuItem>,
    pub(crate) search_entry_types: ContextMenuLayout<SearchEntryTypePreset>,
    pub(crate) list_columns: ContextMenuLayout<ListColumnKind>,
    pub(crate) sidebar_bookmark: ContextMenuLayout<BookmarkMenuItem>,
    pub(crate) sidebar_device: ContextMenuLayout<SidebarDeviceAction>,
    pub(crate) network_connection: ContextMenuLayout<SidebarNetworkConnectionAction>,
}

/// 文件条目菜单的一级结构:普通行 / 组行(锚点 + 可见成员)。
/// 菜单渲染与空菜单判定共用;组成员不占一级行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileEntryMenuEntry {
    Item(FileAreaMenuItem),
    Group {
        anchor: FileAreaMenuItem,
        members: Vec<FileAreaMenuItem>,
    },
}

/// 选中的这一批能做哪些事：打开菜单时按选中集合算好，条目是否出现只读这一份，
/// 渲染层不再各自去猜选中集合。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SelectionMenuAvailability {
    pub(crate) can_batch_rename: bool,
    /// 选中项含远程挂载路径时为 false:gvfs 上的 symlink 不可靠,菜单隐藏「创建符号链接」。
    pub(crate) can_create_symlink: bool,
    /// 选中里至少有一个转换对话框会收的文件；没有的话对话框开不起来，菜单就不给这一项。
    pub(crate) can_convert: bool,
    /// 点中的是当前用户进不去的文件夹。
    pub(crate) can_open_as_administrator: bool,
    /// 点中的是外壳格式的压缩包（安装包、电子书……）：双击不进去，菜单给「查看归档内容」。
    pub(crate) can_browse_archive: bool,
}

/// 菜单布局的存储无关形态:8 页 × 有序 (id, visible)。由 config 层与 Stored 结构互转。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ContextMenuLayoutConfigValues {
    pub(crate) file_entry: Vec<(String, bool)>,
    pub(crate) file_blank: Vec<(String, bool)>,
    pub(crate) trash: Vec<(String, bool)>,
    pub(crate) search_entry_types: Vec<(String, bool)>,
    pub(crate) list_columns: Vec<(String, bool)>,
    pub(crate) sidebar_bookmark: Vec<(String, bool)>,
    pub(crate) sidebar_device: Vec<(String, bool)>,
    pub(crate) network_connection: Vec<(String, bool)>,
}

impl ContextMenuPreferences {
    pub(crate) fn defaults() -> Self {
        Self {
            file_entry: ContextMenuLayout::all_visible(FILE_ENTRY_MENU_ITEMS),
            file_blank: ContextMenuLayout::all_visible(FILE_BLANK_MENU_ITEMS),
            trash: ContextMenuLayout::all_visible(TRASH_MENU_ITEMS),
            search_entry_types: ContextMenuLayout::all_visible(SearchEntryTypePreset::ALL),
            list_columns: ContextMenuLayout::all_visible(ListColumnKind::ALL),
            sidebar_bookmark: ContextMenuLayout::all_visible(BOOKMARK_MENU_ITEMS),
            sidebar_device: ContextMenuLayout::all_visible(
                device_action_config_values::DEVICE_MENU_ITEMS,
            ),
            network_connection: ContextMenuLayout::all_visible(
                network_action_config_values::NETWORK_MENU_ITEMS,
            ),
        }
    }

    pub(crate) fn to_config_values(&self) -> ContextMenuLayoutConfigValues {
        ContextMenuLayoutConfigValues {
            file_entry: self.file_entry.to_config_values(|item| item.config_value()),
            file_blank: self.file_blank.to_config_values(|item| item.config_value()),
            trash: self.trash.to_config_values(|item| item.config_value()),
            search_entry_types: self
                .search_entry_types
                .to_config_values(search_entry_type_config_value),
            list_columns: self
                .list_columns
                .to_config_values(|kind| kind.config_value()),
            sidebar_bookmark: self
                .sidebar_bookmark
                .to_config_values(|item| item.config_value()),
            sidebar_device: self
                .sidebar_device
                .to_config_values(device_action_config_values::device_config_value),
            network_connection: self
                .network_connection
                .to_config_values(network_action_config_values::network_config_value),
        }
    }

    pub(crate) fn from_config_values(values: &ContextMenuLayoutConfigValues) -> Self {
        Self {
            file_entry: ContextMenuLayout::normalized_from_stored(
                &values.file_entry,
                &FILE_ENTRY_MENU_ITEMS,
                FileAreaMenuItem::from_config_value,
            ),
            file_blank: ContextMenuLayout::normalized_from_stored(
                &values.file_blank,
                &FILE_BLANK_MENU_ITEMS,
                FileAreaMenuItem::from_config_value,
            ),
            trash: ContextMenuLayout::normalized_from_stored(
                &values.trash,
                &TRASH_MENU_ITEMS,
                TrashMenuItem::from_config_value,
            ),
            search_entry_types: ContextMenuLayout::normalized_from_stored(
                &values.search_entry_types,
                &SearchEntryTypePreset::ALL,
                search_entry_type_from_config_value,
            ),
            list_columns: ContextMenuLayout::normalized_from_stored(
                &values.list_columns,
                &ListColumnKind::ALL,
                ListColumnKind::from_config_value,
            ),
            sidebar_bookmark: ContextMenuLayout::normalized_from_stored(
                &values.sidebar_bookmark,
                &BOOKMARK_MENU_ITEMS,
                BookmarkMenuItem::from_config_value,
            ),
            sidebar_device: ContextMenuLayout::normalized_from_stored(
                &values.sidebar_device,
                &device_action_config_values::DEVICE_MENU_ITEMS,
                device_action_config_values::device_from_config_value,
            ),
            network_connection: ContextMenuLayout::normalized_from_stored(
                &values.network_connection,
                &network_action_config_values::NETWORK_MENU_ITEMS,
                network_action_config_values::network_from_config_value,
            ),
        }
    }

    // ---- 菜单渲染取数(也是构造边界空菜单判定的唯一来源) ----

    pub(crate) fn file_entry_menu_entries(
        &self,
        place: FileMenuPlace,
        target_kind: FileMenuTargetKind,
        selection: SelectionMenuAvailability,
    ) -> Vec<FileEntryMenuEntry> {
        let eligible = |entry: &ContextMenuEntry<FileAreaMenuItem>| {
            entry.visible
                && match entry.item {
                    FileAreaMenuItem::FileChecksum => target_kind == FileMenuTargetKind::File,
                    FileAreaMenuItem::AddToFavorites => target_kind == FileMenuTargetKind::Folder,
                    FileAreaMenuItem::BatchRename => selection.can_batch_rename,
                    FileAreaMenuItem::CreateSymlink => selection.can_create_symlink,
                    FileAreaMenuItem::ConvertFormat => selection.can_convert,
                    FileAreaMenuItem::OpenAsAdministrator => selection.can_open_as_administrator,
                    FileAreaMenuItem::BrowseArchive => selection.can_browse_archive,
                    FileAreaMenuItem::OpenContainingFolder => place == FileMenuPlace::SearchResults,
                    FileAreaMenuItem::Paste
                    | FileAreaMenuItem::NewEntry
                    | FileAreaMenuItem::NewFolderFromSelection => place == FileMenuPlace::Folder,
                    _ => true,
                }
        };
        let mut entries = Vec::new();
        for entry in &self.file_entry.entries {
            if !eligible(entry) {
                continue;
            }
            // 成员不占一级行,由所属组锚点收进子菜单。
            if file_entry_group_anchor_of(entry.item).is_some() {
                continue;
            }
            let Some(group) = file_entry_group_of(entry.item) else {
                entries.push(FileEntryMenuEntry::Item(entry.item));
                continue;
            };
            let members: Vec<_> = self
                .file_entry
                .entries
                .iter()
                .filter(|candidate| eligible(candidate) && group.members.contains(&candidate.item))
                .map(|candidate| candidate.item)
                .collect();
            // 「新建...」子菜单硬编码行恒在,成员空也保持组行;
            // 动作锚点成员空时退化为普通行;纯触发器(工具)成员空时整行省略。
            if members.is_empty() && entry.item != FileAreaMenuItem::NewEntry {
                if entry.item.is_pure_trigger() {
                    continue;
                }
                entries.push(FileEntryMenuEntry::Item(entry.item));
                continue;
            }
            entries.push(FileEntryMenuEntry::Group {
                anchor: entry.item,
                members,
            });
        }
        entries
    }

    pub(crate) fn file_blank_items(&self) -> Vec<FileAreaMenuItem> {
        self.file_blank.ordered_visible_where(|_| true)
    }

    pub(crate) fn trash_items(&self, has_target: bool) -> Vec<TrashMenuItem> {
        self.trash.ordered_visible_where(|item| match item {
            TrashMenuItem::Restore
            | TrashMenuItem::DeletePermanently
            | TrashMenuItem::Properties => has_target,
            TrashMenuItem::EmptyTrash => true,
        })
    }

    pub(crate) fn search_entry_type_items(&self) -> Vec<SearchEntryTypePreset> {
        self.search_entry_types.ordered_visible_where(|_| true)
    }

    /// Name 列沿用既有 Required 语义,无论配置如何恒出现在菜单里。
    pub(crate) fn list_column_items(&self) -> Vec<ListColumnKind> {
        self.list_columns
            .entries
            .iter()
            .filter(|entry| entry.visible || entry.item == ListColumnKind::Name)
            .map(|entry| entry.item)
            .collect()
    }

    pub(crate) fn sidebar_bookmark_items(&self) -> Vec<BookmarkMenuItem> {
        self.sidebar_bookmark.ordered_visible_where(|_| true)
    }

    pub(crate) fn sidebar_device_items(
        &self,
        available_actions: impl IntoIterator<Item = SidebarDeviceAction>,
    ) -> Vec<SidebarDeviceAction> {
        let available: Vec<_> = available_actions.into_iter().collect();
        self.sidebar_device
            .ordered_visible_where(|action| available.contains(action))
    }

    pub(crate) fn network_connection_items(
        &self,
        available_actions: impl IntoIterator<Item = SidebarNetworkConnectionAction>,
    ) -> Vec<SidebarNetworkConnectionAction> {
        let available: Vec<_> = available_actions.into_iter().collect();
        self.network_connection
            .ordered_visible_where(|action| available.contains(action))
    }
}

/// 设置页翻页器的页序(与翻页展示顺序一致)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextMenuSettingsPage {
    FileEntry,
    FileBlank,
    Trash,
    SearchEntryTypes,
    ListColumns,
    SidebarBookmark,
    SidebarDevice,
    NetworkConnection,
}

pub(crate) const CONTEXT_MENU_SETTINGS_PAGES: [ContextMenuSettingsPage; 8] = [
    ContextMenuSettingsPage::FileEntry,
    ContextMenuSettingsPage::FileBlank,
    ContextMenuSettingsPage::Trash,
    ContextMenuSettingsPage::SearchEntryTypes,
    ContextMenuSettingsPage::ListColumns,
    ContextMenuSettingsPage::SidebarBookmark,
    ContextMenuSettingsPage::SidebarDevice,
    ContextMenuSettingsPage::NetworkConnection,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextMenuSettingsPageStep {
    Previous,
    Next,
}

/// 设置列表的相邻行中心距:行内容高 24 + 行间距 4×2 + 分隔线 1,
/// 与菜单预览面板的实际渲染保持一致,拖拽换位与被拖行位移都按它折算。
pub(crate) const CONTEXT_MENU_SETTINGS_ROW_PITCH: f32 = 33.0;

/// 「右键菜单」设置列表的拖拽状态。origin 在首次移动时记录
/// (设置窗口的指针位置不写共享 cursor_position)。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ContextMenuSettingsDragState {
    pub(crate) page: ContextMenuSettingsPage,
    /// 拖拽起始行号,换位目标由它 + 光标纵向偏移折算。
    pub(crate) source_index: usize,
    /// 被拖行当前所在行号,随每次换位更新。
    pub(crate) current_index: usize,
    pub(crate) origin: Option<Point>,
    pub(crate) latest: Option<Point>,
    pub(crate) order_changed: bool,
}

impl ContextMenuSettingsDragState {
    pub(crate) fn new(page: ContextMenuSettingsPage, source_index: usize) -> Self {
        Self {
            page,
            source_index,
            current_index: source_index,
            origin: None,
            latest: None,
            order_changed: false,
        }
    }
}

/// 设置页列表的页无关行模型:异构布局类型被封装在 ContextMenuPreferences 内部。
/// entry_index 是该行在所属布局 entries 里的真实下标(眼睛开关与拖拽换位的落点,
/// 对文件条目页与行号不同,其余页恒等);group_anchor 标记组行(带 ▸ 与悬停成员面板)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextMenuSettingsRow {
    pub(crate) label: String,
    pub(crate) icon: IconSymbol,
    pub(crate) visible: bool,
    pub(crate) locked: bool,
    pub(crate) entry_index: usize,
    pub(crate) group_anchor: Option<FileAreaMenuItem>,
}

impl ContextMenuSettingsPage {
    pub(crate) fn label(self) -> String {
        match self {
            Self::FileEntry => tr!("File entry menu"),
            Self::FileBlank => tr!("Blank area menu"),
            Self::Trash => tr!("Trash menu"),
            Self::SearchEntryTypes => tr!("Search type filters"),
            Self::ListColumns => tr!("List columns menu"),
            Self::SidebarBookmark => tr!("Favorites menu"),
            Self::SidebarDevice => tr!("Devices menu"),
            Self::NetworkConnection => tr!("Network menu"),
        }
    }

    pub(crate) fn stepped(self, step: ContextMenuSettingsPageStep) -> Self {
        let position = CONTEXT_MENU_SETTINGS_PAGES
            .iter()
            .position(|page| *page == self)
            .unwrap_or(0);
        let count = CONTEXT_MENU_SETTINGS_PAGES.len();
        let next = match step {
            ContextMenuSettingsPageStep::Previous => (position + count - 1) % count,
            ContextMenuSettingsPageStep::Next => (position + 1) % count,
        };
        CONTEXT_MENU_SETTINGS_PAGES[next]
    }
}

impl ContextMenuPreferences {
    pub(crate) fn settings_rows(
        &self,
        page: ContextMenuSettingsPage,
    ) -> Vec<ContextMenuSettingsRow> {
        match page {
            ContextMenuSettingsPage::FileEntry => self.file_entry_settings_rows(),
            ContextMenuSettingsPage::FileBlank => settings_rows_for(
                &self.file_blank,
                FileAreaMenuItem::label,
                FileAreaMenuItem::icon,
            ),
            ContextMenuSettingsPage::Trash => {
                settings_rows_for(&self.trash, TrashMenuItem::label, TrashMenuItem::icon)
            }
            ContextMenuSettingsPage::SearchEntryTypes => {
                // 该菜单本体是勾选行,无图标;设置页用占位图标,视图层按页渲染勾选框。
                settings_rows_for(
                    &self.search_entry_types,
                    SearchEntryTypePreset::label,
                    |_| IconSymbol::File,
                )
            }
            ContextMenuSettingsPage::ListColumns => self
                .list_columns
                .entries
                .iter()
                .enumerate()
                .map(|(entry_index, entry)| ContextMenuSettingsRow {
                    label: entry.item.label(),
                    icon: IconSymbol::List,
                    visible: entry.visible || entry.item == ListColumnKind::Name,
                    locked: entry.item == ListColumnKind::Name,
                    entry_index,
                    group_anchor: None,
                })
                .collect(),
            ContextMenuSettingsPage::SidebarBookmark => settings_rows_for(
                &self.sidebar_bookmark,
                BookmarkMenuItem::label,
                BookmarkMenuItem::icon,
            ),
            ContextMenuSettingsPage::SidebarDevice => self
                .sidebar_device
                .entries
                .iter()
                .enumerate()
                .map(|(entry_index, entry)| ContextMenuSettingsRow {
                    label: device_settings_label(entry.item),
                    icon: IconSymbol::HardDrive,
                    visible: entry.visible,
                    locked: false,
                    entry_index,
                    group_anchor: None,
                })
                .collect(),
            ContextMenuSettingsPage::NetworkConnection => self
                .network_connection
                .entries
                .iter()
                .enumerate()
                .map(|(entry_index, entry)| ContextMenuSettingsRow {
                    label: entry.item.label(),
                    icon: network_action_config_values::network_icon(entry.item),
                    visible: entry.visible,
                    locked: false,
                    entry_index,
                    group_anchor: None,
                })
                .collect(),
        }
    }

    pub(crate) fn toggle_settings_row(&mut self, page: ContextMenuSettingsPage, index: usize) {
        if page == ContextMenuSettingsPage::ListColumns {
            if self
                .list_columns
                .entries
                .get(index)
                .is_some_and(|entry| entry.item == ListColumnKind::Name)
            {
                return;
            }
            self.list_columns.toggle(index);
            return;
        }
        match page {
            ContextMenuSettingsPage::FileEntry => self.file_entry.toggle(index),
            ContextMenuSettingsPage::FileBlank => self.file_blank.toggle(index),
            ContextMenuSettingsPage::Trash => self.trash.toggle(index),
            ContextMenuSettingsPage::SearchEntryTypes => self.search_entry_types.toggle(index),
            ContextMenuSettingsPage::SidebarBookmark => self.sidebar_bookmark.toggle(index),
            ContextMenuSettingsPage::SidebarDevice => self.sidebar_device.toggle(index),
            ContextMenuSettingsPage::NetworkConnection => self.network_connection.toggle(index),
            ContextMenuSettingsPage::ListColumns => unreachable!(),
        }
    }

    pub(crate) fn reorder_settings_row(
        &mut self,
        page: ContextMenuSettingsPage,
        from: usize,
        to: usize,
    ) {
        match page {
            ContextMenuSettingsPage::FileEntry => {
                // 行号映射到锚点条目下标后再换位;成员条目不随动,渲染按组收纳,
                // 视觉上整组(触发行+子菜单)一起移动。
                let rows = self.file_entry_settings_rows();
                if let (Some(from_row), Some(to_row)) = (rows.get(from), rows.get(to)) {
                    self.file_entry
                        .reordered(from_row.entry_index, to_row.entry_index);
                }
            }
            ContextMenuSettingsPage::FileBlank => self.file_blank.reordered(from, to),
            ContextMenuSettingsPage::Trash => self.trash.reordered(from, to),
            ContextMenuSettingsPage::SearchEntryTypes => {
                self.search_entry_types.reordered(from, to)
            }
            ContextMenuSettingsPage::ListColumns => self.list_columns.reordered(from, to),
            ContextMenuSettingsPage::SidebarBookmark => self.sidebar_bookmark.reordered(from, to),
            ContextMenuSettingsPage::SidebarDevice => self.sidebar_device.reordered(from, to),
            ContextMenuSettingsPage::NetworkConnection => {
                self.network_connection.reordered(from, to)
            }
        }
    }

    pub(crate) fn reset_settings_page(&mut self, page: ContextMenuSettingsPage) {
        match page {
            ContextMenuSettingsPage::FileEntry => {
                self.file_entry = ContextMenuLayout::all_visible(FILE_ENTRY_MENU_ITEMS)
            }
            ContextMenuSettingsPage::FileBlank => {
                self.file_blank = ContextMenuLayout::all_visible(FILE_BLANK_MENU_ITEMS)
            }
            ContextMenuSettingsPage::Trash => {
                self.trash = ContextMenuLayout::all_visible(TRASH_MENU_ITEMS)
            }
            ContextMenuSettingsPage::SearchEntryTypes => {
                self.search_entry_types = ContextMenuLayout::all_visible(SearchEntryTypePreset::ALL)
            }
            ContextMenuSettingsPage::ListColumns => {
                self.list_columns = ContextMenuLayout::all_visible(ListColumnKind::ALL)
            }
            ContextMenuSettingsPage::SidebarBookmark => {
                self.sidebar_bookmark = ContextMenuLayout::all_visible(BOOKMARK_MENU_ITEMS)
            }
            ContextMenuSettingsPage::SidebarDevice => {
                self.sidebar_device =
                    ContextMenuLayout::all_visible(device_action_config_values::DEVICE_MENU_ITEMS)
            }
            ContextMenuSettingsPage::NetworkConnection => {
                self.network_connection =
                    ContextMenuLayout::all_visible(network_action_config_values::NETWORK_MENU_ITEMS)
            }
        }
    }
}

/// 存储里缺的项（新版本才有的）插回的位置：默认顺序里排在它前面、且已在列表里的最近一项
/// 之后，一项都没有就放最前。追加到末尾会让新项跑到用户排好的菜单或表头最后。
pub(crate) fn insertion_index_by_default_order<Stored, I: Copy + PartialEq>(
    existing: &[Stored],
    default_order: &[I],
    item: I,
    item_of: impl Fn(&Stored) -> I,
) -> usize {
    let preceding = default_order
        .iter()
        .position(|candidate| *candidate == item)
        .map_or(default_order, |position| &default_order[..position]);
    preceding
        .iter()
        .rev()
        .find_map(|previous| {
            existing
                .iter()
                .position(|entry| item_of(entry) == *previous)
        })
        .map_or(0, |index| index + 1)
}

fn settings_rows_for<I: Copy + PartialEq>(
    layout: &ContextMenuLayout<I>,
    label: impl Fn(I) -> String,
    icon: impl Fn(I) -> IconSymbol,
) -> Vec<ContextMenuSettingsRow> {
    layout
        .entries
        .iter()
        .enumerate()
        .map(|(entry_index, entry)| ContextMenuSettingsRow {
            label: label(entry.item),
            icon: icon(entry.item),
            visible: entry.visible,
            locked: false,
            entry_index,
            group_anchor: None,
        })
        .collect()
}

impl ContextMenuPreferences {
    /// 文件条目页的顶级行:非成员项 + 组锚点行;成员只出现在悬停成员面板里。
    fn file_entry_settings_rows(&self) -> Vec<ContextMenuSettingsRow> {
        self.file_entry
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| file_entry_group_anchor_of(entry.item).is_none())
            .map(|(entry_index, entry)| ContextMenuSettingsRow {
                label: entry.item.label(),
                icon: entry.item.icon(),
                visible: entry.visible,
                locked: false,
                entry_index,
                group_anchor: file_entry_group_of(entry.item).map(|group| group.anchor),
            })
            .collect()
    }

    /// 文件条目页悬停成员面板的成员行:独立眼睛开关,无拖拽手柄。
    pub(crate) fn file_entry_settings_member_rows(
        &self,
        anchor: FileAreaMenuItem,
    ) -> Vec<ContextMenuSettingsRow> {
        let Some(group) = file_entry_group_of(anchor) else {
            return Vec::new();
        };
        self.file_entry
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| group.members.contains(&entry.item))
            .map(|(entry_index, entry)| ContextMenuSettingsRow {
                label: entry.item.label(),
                icon: entry.item.icon(),
                visible: entry.visible,
                locked: false,
                entry_index,
                group_anchor: None,
            })
            .collect()
    }
}

fn device_settings_label(action: SidebarDeviceAction) -> String {
    match action {
        SidebarDeviceAction::Unlock => tr!("Unlock"),
        SidebarDeviceAction::Mount => tr!("Mount"),
        SidebarDeviceAction::Unmount => tr!("Unmount"),
        SidebarDeviceAction::Eject => tr!("Eject"),
    }
}
