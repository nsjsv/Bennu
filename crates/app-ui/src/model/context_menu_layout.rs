//! 右键菜单的用户自定义布局:每个菜单一份有序条目列表(项 + 可见性)。
//!
//! 该模块是菜单项顺序与可见性的单一事实来源:菜单渲染(floating_panels)、
//! ContextMenuState 构造边界的空菜单判定、设置页展示与编辑都从这里取数据。

use super::context_menu_items::*;
use super::menu_buttons::MenuButtons;
use crate::model::{FileMenuPlace, FileMenuTargetKind, ListColumnKind, SearchEntryTypePreset};
use crate::network_connections::SidebarNetworkConnectionAction;
use crate::sidebar_devices::SidebarDeviceAction;
use bennu_theme::icons::IconSymbol;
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
    pub(crate) file_entry_buttons: MenuButtons,
    pub(crate) file_blank_buttons: MenuButtons,
    /// 横按钮的图标下面写不写名字，两个菜单一样。
    pub(crate) button_names: bool,
    pub(crate) trash: ContextMenuLayout<TrashMenuItem>,
    pub(crate) search_entry_types: ContextMenuLayout<SearchEntryTypePreset>,
    pub(crate) list_columns: ContextMenuLayout<ListColumnKind>,
    pub(crate) sidebar_bookmark: ContextMenuLayout<BookmarkMenuItem>,
    pub(crate) sidebar_device: ContextMenuLayout<SidebarDeviceAction>,
    pub(crate) network_connection: ContextMenuLayout<SidebarNetworkConnectionAction>,
}

/// 文件条目菜单、空白处菜单的一级结构:普通行 / 组行(锚点 + 可见成员)。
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
    /// 只选了一个启动器（`.desktop`）。
    pub(crate) can_edit_launcher: bool,
    pub(crate) can_edit_article: bool,
    /// 只选了一个能跑的程序、脚本。
    pub(crate) can_run: bool,
}

impl SelectionMenuAvailability {
    /// 菜单在 `place`、对着 `target_kind` 弹出来时，这一批用不用得上 `item`。行和横按钮都问这里。
    pub(crate) fn offers(
        self,
        item: FileAreaMenuItem,
        place: FileMenuPlace,
        target_kind: FileMenuTargetKind,
    ) -> bool {
        match item {
            FileAreaMenuItem::FileChecksum => target_kind == FileMenuTargetKind::File,
            FileAreaMenuItem::AddToFavorites => target_kind == FileMenuTargetKind::Folder,
            FileAreaMenuItem::BatchRename => self.can_batch_rename,
            FileAreaMenuItem::CreateSymlink => self.can_create_symlink,
            FileAreaMenuItem::ConvertFormat => self.can_convert,
            FileAreaMenuItem::OpenAsAdministrator => self.can_open_as_administrator,
            FileAreaMenuItem::BrowseArchive => self.can_browse_archive,
            FileAreaMenuItem::EditLauncher => self.can_edit_launcher,
            FileAreaMenuItem::EditArticle => self.can_edit_article,
            FileAreaMenuItem::Run => self.can_run,
            FileAreaMenuItem::OpenContainingFolder => place == FileMenuPlace::SearchResults,
            FileAreaMenuItem::Paste
            | FileAreaMenuItem::NewEntry
            | FileAreaMenuItem::NewFile
            | FileAreaMenuItem::NewFolder
            | FileAreaMenuItem::NewFolderFromSelection => place == FileMenuPlace::Folder,
            _ => true,
        }
    }
}

/// 菜单布局的存储无关形态:8 页 × 有序 (id, visible)，和横按钮。由 config 层与 Stored 结构互转。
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
    /// `None` 是没存过（有横按钮以前的配置）。
    pub(crate) buttons: Option<MenuButtonConfigValues>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MenuButtonConfigValues {
    pub(crate) file_entry: Vec<String>,
    pub(crate) file_blank: Vec<String>,
    pub(crate) named: bool,
}

impl ContextMenuPreferences {
    pub(crate) fn defaults() -> Self {
        Self {
            file_entry: ContextMenuLayout::all_visible(FILE_ENTRY_MENU_ITEMS),
            file_blank: ContextMenuLayout::all_visible(FILE_BLANK_MENU_ITEMS),
            file_entry_buttons: MenuButtons::for_entries(),
            file_blank_buttons: MenuButtons::for_blank_area(),
            button_names: true,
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
            buttons: Some(MenuButtonConfigValues {
                file_entry: self.file_entry_buttons.to_config_values(),
                file_blank: self.file_blank_buttons.to_config_values(),
                named: self.button_names,
            }),
        }
    }

    pub(crate) fn from_config_values(values: &ContextMenuLayoutConfigValues) -> Self {
        let (file_entry_buttons, file_blank_buttons, button_names) = match &values.buttons {
            Some(buttons) => (
                MenuButtons::from_config_values(&buttons.file_entry),
                MenuButtons::from_config_values(&buttons.file_blank),
                buttons.named,
            ),
            None => (
                MenuButtons::for_entries(),
                MenuButtons::for_blank_area(),
                true,
            ),
        };
        Self {
            file_entry_buttons,
            file_blank_buttons,
            button_names,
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
        grouped_entries(&self.file_entry, |item| {
            selection.offers(item, place, target_kind)
        })
    }

    pub(crate) fn file_blank_menu_entries(&self) -> Vec<FileEntryMenuEntry> {
        grouped_entries(&self.file_blank, |_| true)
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

impl ContextMenuLayout<FileAreaMenuItem> {
    /// `anchor` 收着的那一组里看得见、`offered` 说用得上的成员；没收着东西的是空的。
    pub(crate) fn shown_members(
        &self,
        anchor: FileAreaMenuItem,
        offered: impl Fn(FileAreaMenuItem) -> bool,
    ) -> Vec<FileAreaMenuItem> {
        let Some(group) = file_entry_group_of(anchor) else {
            return Vec::new();
        };
        self.ordered_visible_where(|item| group.members.contains(item) && offered(*item))
    }
}

/// 看得见、`offered` 说用得上的各项，成员收进自己那一组。
fn grouped_entries(
    layout: &ContextMenuLayout<FileAreaMenuItem>,
    offered: impl Fn(FileAreaMenuItem) -> bool,
) -> Vec<FileEntryMenuEntry> {
    let items = layout.ordered_visible_where(|item| offered(*item));
    let mut entries = Vec::new();
    for item in &items {
        if file_entry_group_anchor_of(*item).is_some() {
            continue;
        }
        let members = layout.shown_members(*item, &offered);
        // 成员一个都没有：自己有事做的（没收着东西的也是）成普通行，只会展开的整行省略。
        match (members.is_empty(), item.is_pure_trigger()) {
            (false, _) => entries.push(FileEntryMenuEntry::Group {
                anchor: *item,
                members,
            }),
            (true, false) => entries.push(FileEntryMenuEntry::Item(*item)),
            (true, true) => {}
        }
    }
    entries
}

/// 设置页翻页器的页序(与翻页展示顺序一致)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

/// 设置页列表的页无关行模型:异构布局类型被封装在 ContextMenuPreferences 内部。
/// entry_index 是该行在所属布局 entries 里的真实下标(眼睛开关、拖着换位都按它,
/// 有分组的菜单里和行号不同);group_anchor 标记组行(点 › 展开成员);button 是它放到横按钮
/// 那一排时的那一项,放不上去的没有。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextMenuSettingsRow {
    pub(crate) label: String,
    pub(crate) icon: IconSymbol,
    pub(crate) visible: bool,
    pub(crate) locked: bool,
    pub(crate) entry_index: usize,
    pub(crate) group_anchor: Option<FileAreaMenuItem>,
    pub(crate) button: Option<FileAreaMenuItem>,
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
}

impl ContextMenuPreferences {
    pub(crate) fn settings_rows(
        &self,
        page: ContextMenuSettingsPage,
    ) -> Vec<ContextMenuSettingsRow> {
        match page {
            ContextMenuSettingsPage::FileEntry => grouped_settings_rows(&self.file_entry),
            ContextMenuSettingsPage::FileBlank => grouped_settings_rows(&self.file_blank),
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
                    button: None,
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
                    button: None,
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
                    button: None,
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

    /// `from`、`to` 是布局里的真实下标（[`ContextMenuSettingsRow::entry_index`]）。挪组的锚点时成员不跟着挪：
    /// 画的时候按组收，看着是整组一起走。
    pub(crate) fn reorder_settings_row(
        &mut self,
        page: ContextMenuSettingsPage,
        from: usize,
        to: usize,
    ) {
        match page {
            ContextMenuSettingsPage::FileEntry => self.file_entry.reordered(from, to),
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
                self.file_entry = ContextMenuLayout::all_visible(FILE_ENTRY_MENU_ITEMS);
                self.file_entry_buttons = MenuButtons::for_entries();
            }
            ContextMenuSettingsPage::FileBlank => {
                self.file_blank = ContextMenuLayout::all_visible(FILE_BLANK_MENU_ITEMS);
                self.file_blank_buttons = MenuButtons::for_blank_area();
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
            button: None,
        })
        .collect()
}

/// 有分组的菜单的顶级行:非成员项 + 组锚点行;成员在 [`ContextMenuPreferences::settings_member_rows`]。
fn grouped_settings_rows(
    layout: &ContextMenuLayout<FileAreaMenuItem>,
) -> Vec<ContextMenuSettingsRow> {
    let rows = settings_rows_for(layout, FileAreaMenuItem::label, FileAreaMenuItem::icon);
    let items = layout.entries.iter().map(|entry| entry.item);
    rows.into_iter()
        .zip(items)
        .filter(|(_, item)| file_entry_group_anchor_of(*item).is_none())
        .map(|(row, item)| ContextMenuSettingsRow {
            group_anchor: file_entry_group_of(item).map(|group| group.anchor),
            button: item.can_be_a_button().then_some(item),
            ..row
        })
        .collect()
}

impl ContextMenuPreferences {
    /// 点开的那一组的成员行。
    pub(crate) fn settings_member_rows(
        &self,
        page: ContextMenuSettingsPage,
        anchor: FileAreaMenuItem,
    ) -> Vec<ContextMenuSettingsRow> {
        let layout = match page {
            ContextMenuSettingsPage::FileEntry => &self.file_entry,
            ContextMenuSettingsPage::FileBlank => &self.file_blank,
            _ => unreachable!("别的菜单没有分组"),
        };
        let rows = settings_rows_for(layout, FileAreaMenuItem::label, FileAreaMenuItem::icon);
        let items = layout.entries.iter().map(|entry| entry.item);
        rows.into_iter()
            .zip(items)
            .filter(|(_, item)| file_entry_group_anchor_of(*item) == Some(anchor))
            .map(|(row, item)| ContextMenuSettingsRow {
                button: item.can_be_a_button().then_some(item),
                ..row
            })
            .collect()
    }

    /// 这个菜单最上面的横按钮；没有这一排的菜单是 `None`。
    pub(crate) fn buttons(&self, page: ContextMenuSettingsPage) -> Option<&MenuButtons> {
        match page {
            ContextMenuSettingsPage::FileEntry => Some(&self.file_entry_buttons),
            ContextMenuSettingsPage::FileBlank => Some(&self.file_blank_buttons),
            ContextMenuSettingsPage::Trash
            | ContextMenuSettingsPage::SearchEntryTypes
            | ContextMenuSettingsPage::ListColumns
            | ContextMenuSettingsPage::SidebarBookmark
            | ContextMenuSettingsPage::SidebarDevice
            | ContextMenuSettingsPage::NetworkConnection => None,
        }
    }

    /// `page` 的菜单里放成横按钮以后右键能展开的那几项：收着一组、组里还有看得见的。
    pub(crate) fn unfolding_buttons(&self, page: ContextMenuSettingsPage) -> Vec<FileAreaMenuItem> {
        let layout = match page {
            ContextMenuSettingsPage::FileEntry => &self.file_entry,
            ContextMenuSettingsPage::FileBlank => &self.file_blank,
            ContextMenuSettingsPage::Trash
            | ContextMenuSettingsPage::SearchEntryTypes
            | ContextMenuSettingsPage::ListColumns
            | ContextMenuSettingsPage::SidebarBookmark
            | ContextMenuSettingsPage::SidebarDevice
            | ContextMenuSettingsPage::NetworkConnection => return Vec::new(),
        };
        let items = layout.entries.iter().map(|entry| entry.item);
        items
            .filter(|item| item.can_be_a_button())
            .filter(|item| !layout.shown_members(*item, |_| true).is_empty())
            .collect()
    }

    pub(crate) fn set_buttons(&mut self, page: ContextMenuSettingsPage, buttons: MenuButtons) {
        match page {
            ContextMenuSettingsPage::FileEntry => self.file_entry_buttons = buttons,
            ContextMenuSettingsPage::FileBlank => self.file_blank_buttons = buttons,
            _ => unreachable!("别的菜单没有横按钮"),
        }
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
