//! 文件区：详细列表或图标网格，看的是现在这个标签的条目。选中、排序都交给状态机，下次描述照它画。

use std::rc::Rc;

use bennu_preview::entry_icons::file_entry_icon;
use file_core::{FileKind, SortDirection};
use tondo_ui::{
    column, details, grid, row, space, text, Align, Column, Element, List, Selection, SortOrder,
    TextSize, Tone,
};

use super::MainShell;
use crate::app::FileBrowser;
use crate::list_cell_text::column_text;
use crate::model::{BrowserViewMode, ListColumnConfig, ListColumnKind, ListSelection, Message};

/// 行高、图标边长在默认密度下多大（逻辑像素），别的密度按比例。
const ROW_HEIGHT: f32 = 34.0;
const ROW_ICON: f32 = 20.0;
const NAME_GAP: f32 = 10.0;

pub(super) fn files(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let tab = browser.tab();
    let pane = browser.active_pane_id();
    let list = match tab.view_mode() {
        BrowserViewMode::Icons => icon_grid(browser),
        // 分栏视图搬过来之前先按列表看。
        BrowserViewMode::List | BrowserViewMode::Columns => detail_list(browser),
    };
    let chosen = browser.list_selection();
    let entries = tab.entries.clone();
    let positions = entries.clone();
    list.order(
        move |index| entries[index].path().to_path_buf(),
        move |path: &std::path::PathBuf| positions.position(path),
    )
    .selection(Selection::new(chosen.ranges, chosen.anchor, chosen.cursor))
    .on_select(move |shell: &mut MainShell, selection: Selection| {
        let chosen = ListSelection {
            ranges: selection.ranges().to_vec(),
            anchor: selection.anchor(),
            cursor: selection.cursor(),
        };
        shell.dispatch(Message::ListSelectionChosen(pane, chosen));
    })
    .on_activate(|shell: &mut MainShell, index| {
        let entry = &shell.browser.tab().entries[index];
        let path = entry.path().to_path_buf();
        let message = match entry.followed_kind() {
            FileKind::Directory => Message::NavigateTo(path),
            _ => Message::OpenPath(path),
        };
        shell.dispatch(message);
    })
    .focused(true)
    .background(Tone::Card)
    .into()
}

fn detail_list(browser: &FileBrowser) -> List<MainShell> {
    let preferences = &browser.user_config().list_view_preferences;
    let location = &browser.tab().location;
    let visible: Vec<&ListColumnConfig> = preferences
        .visible_columns()
        .filter(|column| column.kind.applies_at(location))
        .collect();
    let kinds: Rc<[ListColumnKind]> = visible.iter().map(|column| column.kind).collect();
    let columns = visible
        .iter()
        .map(|config| {
            let column = Column::new(config.kind.label(), config.width);
            match config.kind {
                ListColumnKind::Name => column.grow(),
                ListColumnKind::Size => column.align(Align::End),
                _ => column,
            }
        })
        .collect();
    let scale = browser.user_config().list_view_density.scale();
    let row_height = (ROW_HEIGHT * scale).round();
    let icon_side = (ROW_ICON * scale).round();
    let pane = browser.active_pane_id();
    let cells = Rc::clone(&kinds);
    let list = details(
        browser.tab().entries.len(),
        row_height,
        columns,
        move |shell: &MainShell, index, column| {
            let browser = &shell.browser;
            let entry = &browser.tab().entries[index];
            let selected = browser
                .tab()
                .selected_paths
                .contains_entry(&browser.tab().entries, index);
            let tone = match selected {
                true => Tone::OnAccentSoft,
                false => Tone::Text,
            };
            match cells[column] {
                ListColumnKind::Name => row![
                    entry_icon(shell, index, icon_side),
                    space(NAME_GAP, 0),
                    text(entry.name().to_string_lossy()).tone(tone),
                ]
                .align(Align::Center)
                .into(),
                kind => text(column_text(browser, entry, &entry.metadata(), kind))
                    .size(TextSize::Caption)
                    .tone(match selected {
                        true => Tone::OnAccentSoft,
                        false => Tone::Muted,
                    })
                    .into(),
            }
        },
    )
    .on_sort(move |shell: &mut MainShell, column| {
        shell.dispatch(Message::ListSortColumnChosen(pane, kinds[column]));
    });
    let sort = preferences.sort();
    let order = match sort.direction {
        SortDirection::Ascending => SortOrder::Ascending,
        SortDirection::Descending => SortOrder::Descending,
    };
    let sorted = visible
        .iter()
        .position(|column| column.kind.sort_field() == Some(sort.field));
    match sorted {
        Some(column) => list.sorted(column, order),
        None => list,
    }
}

fn icon_grid(browser: &FileBrowser) -> List<MainShell> {
    let edge = browser.user_config().icons_icon_edge() as f32;
    let icon_side = (edge * 0.6).round();
    grid(
        browser.tab().entries.len(),
        (edge + 28.0, icon_side + 64.0),
        move |shell: &MainShell, index| {
            let browser = &shell.browser;
            let entry = &browser.tab().entries[index];
            let tone = match browser
                .tab()
                .selected_paths
                .contains_entry(&browser.tab().entries, index)
            {
                true => Tone::OnAccentSoft,
                false => Tone::Text,
            };
            column![
                entry_icon(shell, index, icon_side),
                text(entry.name().to_string_lossy()).tone(tone),
            ]
            .gap(8.0)
            .padding(10)
            .align(Align::Center)
            .width(edge + 16.0)
            .into()
        },
    )
}

fn entry_icon(shell: &MainShell, index: usize, side: f32) -> Element<MainShell> {
    let browser = &shell.browser;
    let icon = file_entry_icon(
        browser.user_config().file_icon_style,
        &browser.tab().entries[index],
    );
    shell.pictures.entry_icon(icon, browser.is_dark(), side)
}
