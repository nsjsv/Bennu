//! 「视图」：文件列表显示什么、多栏视图怎么排、双击空白处做什么。

use file_core::{SortDirection, SortField};
use tondo_ui::{switch, Element};

use super::chrome::page;
use crate::app::FileBrowser;
use crate::config::{BlankDoubleClick, ColumnWidthAdjustMode};
use crate::context_menu_rows::sort_direction_label;
use crate::model::{ListColumnKind, ListSortPreference, Message};
use crate::shortcuts::{ShortcutAction, ShortcutTarget};
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::page::{group, setting, Choices, Note};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DisplayPage {
    hidden: bool,
    recursive_size: bool,
    sort: ListSortPreference,
    sort_field: Choices<SortField>,
    sort_direction: Choices<SortDirection>,
    column_width: Choices<ColumnWidthAdjustMode>,
    visible_columns: Choices<usize>,
    blank_double_click: Choices<BlankDoubleClick>,
}

impl DisplayPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let config = browser.user_config();
        let sort = browser.default_sort();
        Self {
            hidden: browser.options.include_hidden,
            recursive_size: config
                .list_directory_size_display_mode
                .uses_recursive_total_size(),
            sort,
            sort_field: Choices::new(
                ListColumnKind::SORTABLE.map(|(_, field)| field),
                |field| ListColumnKind::sorted_by(*field).label(),
                &sort.field,
            ),
            sort_direction: Choices::new(
                [SortDirection::Ascending, SortDirection::Descending],
                |direction| sort_direction_label(*direction),
                &sort.direction,
            ),
            column_width: Choices::new(
                [
                    ColumnWidthAdjustMode::PerColumn,
                    ColumnWidthAdjustMode::Uniform,
                ],
                |mode| match mode {
                    ColumnWidthAdjustMode::Uniform => tr!("All columns together"),
                    ColumnWidthAdjustMode::PerColumn => tr!("Per column"),
                },
                &config.column_width_adjust_mode,
            ),
            visible_columns: Choices::new(
                [3, 4, 5],
                |count| tr!("%1 columns", count),
                &config.visible_column_count,
            ),
            blank_double_click: blank_double_click_choices(browser),
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let sort = self.sort;
        page(
            app,
            vec![
                group(
                    Some(tr!("File display")),
                    vec![
                        setting(
                            tr!("Show Hidden Files"),
                            None,
                            switch(String::new(), self.hidden).on_toggle(
                                |app: &mut WindowsApp, _| {
                                    app.send(Message::ShowHiddenFilesToggled);
                                },
                            ),
                        ),
                        setting(
                            tr!("Show Recursive Folder Size In List View"),
                            None,
                            switch(String::new(), self.recursive_size).on_toggle(
                                |app: &mut WindowsApp, _| {
                                    app.send(Message::ListDirectorySizeDisplayModeToggled);
                                },
                            ),
                        ),
                        setting(
                            tr!("Default sort"),
                            Some(Note::Hint(tr!(
                                "Used by folders that have no sort order of their own"
                            ))),
                            self.sort_field.dropdown(move |field| {
                                Message::DefaultSortSelected(ListSortPreference { field, ..sort })
                            }),
                        ),
                        setting(
                            tr!("Default sort direction"),
                            None,
                            self.sort_direction.dropdown(move |direction| {
                                Message::DefaultSortSelected(ListSortPreference {
                                    direction,
                                    ..sort
                                })
                            }),
                        ),
                    ],
                ),
                group(
                    Some(tr!("Columns view")),
                    vec![
                        setting(
                            tr!("Column width"),
                            None,
                            self.column_width
                                .dropdown(Message::ColumnWidthAdjustModeSelected),
                        ),
                        setting(
                            tr!("Visible columns"),
                            None,
                            self.visible_columns
                                .dropdown(Message::VisibleColumnCountSelected),
                        ),
                    ],
                ),
                group(
                    Some(tr!("Mouse")),
                    vec![setting(
                        tr!("Double-click on blank area"),
                        None,
                        self.blank_double_click
                            .dropdown(Message::BlankDoubleClickSelected),
                    )],
                ),
            ],
        )
    }
}

/// 不做事、能挑的内置命令（按快捷键设置里的顺序）、动作文件夹里的动作。
fn blank_double_click_choices(browser: &FileBrowser) -> Choices<BlankDoubleClick> {
    let commands = ShortcutAction::all()
        .iter()
        .copied()
        .filter(|action| BlankDoubleClick::offers(*action))
        .map(|action| BlankDoubleClick::Run(action.into()));
    let actions = browser
        .action_library
        .shortcut_targets()
        .map(|(id, _)| BlankDoubleClick::Run(ShortcutTarget::Action(id)));
    Choices::new(
        std::iter::once(BlankDoubleClick::Nothing)
            .chain(commands)
            .chain(actions),
        |choice| match choice {
            BlankDoubleClick::Nothing => tr!("Do nothing"),
            BlankDoubleClick::Run(target) => browser.shortcut_target_label(target),
        },
        &browser.user_config().blank_double_click,
    )
}
