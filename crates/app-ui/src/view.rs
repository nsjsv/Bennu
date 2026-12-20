mod incoming_transfer_panel;
pub(crate) mod keyboard_status;
mod network_connections;
mod info_panel;
mod info_panel_text;
pub(crate) mod property_text;
mod right_dock;
mod search_filter_bar;
mod search_panel;
mod sidebar_panel;
mod super_box;
pub(crate) mod tab_motion;
mod bottom_bar;
mod toolbar;
mod transfer_conflict;
pub(crate) mod transfer_task_row;
mod window_chrome;

pub(crate) use bottom_bar::{bottom_drawer_height};
pub(crate) use sidebar_panel::{location_icon_symbol, SIDEBAR_ROW_HEIGHT, SIDEBAR_ROW_SPACING};
pub(crate) use window_chrome::{main_toolbar_height};

pub(crate) use info_panel::info_field_label;
pub(crate) use info_panel_text::{info_panel_text, InfoPanelText};
pub(crate) use right_dock::dock_panel_label;
pub(crate) use search_panel::{search_box_width};
pub(crate) use super_box::super_box_output_columns;

use std::path::Path;


use bennu_theme::icons::IconSymbol;
use crate::model::BrowserLocation;

// 图标色调词汇已下沉 bennu-theme（主程序与 portal 同源）；这里重导出
// 保持 view 子模块 `use super::{…}` 调用点不变。
pub(crate) use incoming_transfer_panel::incoming_entry_icon;
pub(crate) use network_connections::{
    editor_primary_action_label as network_connection_editor_action,
    editor_title as network_connection_editor_title,
};
pub(crate) use transfer_conflict::{
    conflict_modified_label, conflict_section_title, conflict_size_label, conflict_title,
    ConflictFileSectionKind,
};

/// 标签条左右的内边距、标签之间的间距、一个标签最窄多宽：视图按它排，拖动换位时的让位动画、
/// 切过去后把标签露出来也按它算。
pub(crate) const TAB_STRIP_PADDING_X: f32 = 18.0;
pub(crate) const TAB_SPACING: f32 = 6.0;
/// 再窄，选中的标签（还要放 ×）里名字就只剩几个字了；放不下时按它排、标签条左右滚动。
pub(crate) const TAB_MIN_WIDTH: f32 = 140.0;

/// 标签上的图标和名字：两个外壳的标签条、拖着的标签都用它。
pub(crate) fn tab_title(location: &BrowserLocation) -> (IconSymbol, String) {
    match location {
        BrowserLocation::Directory(directory) => (IconSymbol::Folder, tab_title_text(directory)),
        BrowserLocation::Trash => (IconSymbol::Trash, tr!("Trash")),
        BrowserLocation::Search(search) => (IconSymbol::Search, search_tab_title(search)),
        BrowserLocation::Network(place) => (
            IconSymbol::Network,
            crate::app::network_neighborhood::neighborhood_label(place),
        ),
        BrowserLocation::Administrator(directory) => (IconSymbol::Lock, tab_title_text(directory)),
    }
}

fn search_tab_title(search: &crate::model::SearchWorkspaceState) -> String {
    let terms = search.input.trim();
    if terms.is_empty() {
        tr!("Search")
    } else {
        tr!("Search “%1”", terms)
    }
}

fn tab_title_text(directory: &Path) -> String {
    directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| directory.to_string_lossy().into_owned())
}

