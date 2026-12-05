//! 设置「索引」页：状态卡片、出过的问题、索引哪些位置、排除哪些位置、索引不索引文件内容。

use file_search::{SearchPathConfigurationPhase, SearchRootAvailability};
use iced::Element;

use crate::app::FileBrowser;
use crate::formatting::{format_file_size, format_middle_ellipsized_text};
use crate::model::{Message, SearchPathEntryKind};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{icon_button, normal_button, tooltip, tooltip_bubble};
use bennu_theme::icons::IconSymbol;

use super::index_status_card::{index_status_card, issue_history_rows};
use super::settings_group::{
    control_row, notice_row, path_entry_row, settings_group, switch_row, EntryRow, RowNote,
    SettingsRow,
};
use super::{themed_icon, IconTone};

const ROW_ICON_SIZE: f32 = 14.0;

pub(super) fn index_settings_sections(browser: &FileBrowser) -> Vec<Element<'_, Message>> {
    let service = &browser.search_service;
    let mut sections = vec![index_status_card(service, &browser.home_dir)];
    if !service.incidents.is_empty() {
        sections.push(settings_group(
            tr!("Issue history"),
            None,
            issue_history_rows(service),
        ));
    }
    sections.extend([
        settings_group(
            tr!("Indexed locations"),
            None,
            indexed_location_rows(browser),
        ),
        settings_group(
            tr!("Excluded locations"),
            None,
            excluded_location_rows(browser),
        ),
        settings_group(
            tr!("Content indexing"),
            None,
            vec![content_indexing_row(browser)],
        ),
    ]);
    sections
}

fn indexed_location_rows(browser: &FileBrowser) -> Vec<SettingsRow<'_>> {
    let settings = &browser.search_service.path_settings;
    if settings.confirmed.is_none() {
        return vec![status_notice(tr!("Loading indexed locations..."))];
    }

    let mut rows = path_configuration_state_rows(browser);
    if settings.draft.custom_roots.is_empty() {
        rows.push(status_notice(tr!(
            "Home is indexed by default. Add another location here."
        )));
    } else {
        rows.extend(settings.draft.custom_roots.iter().map(|path| {
            search_path_row(
                path,
                SearchPathEntryKind::CustomRoot,
                configured_root_status(browser, path),
            )
        }));
    }
    rows.push(search_path_input_row(
        SearchPathEntryKind::CustomRoot,
        &settings.custom_root_input,
        settings.picker_in_flight.is_some(),
    ));
    if let Some(notice) = path_picker_failure_notice(browser, SearchPathEntryKind::CustomRoot) {
        rows.push(notice);
    }
    rows
}

fn excluded_location_rows(browser: &FileBrowser) -> Vec<SettingsRow<'_>> {
    let settings = &browser.search_service.path_settings;
    if settings.confirmed.is_none() {
        return vec![status_notice(tr!("Loading excluded locations..."))];
    }

    let mut rows = Vec::new();
    if settings.draft.exclusions.is_empty() {
        rows.push(status_notice(tr!("No additional locations are excluded.")));
    } else {
        rows.extend(
            settings
                .draft
                .exclusions
                .iter()
                .map(|path| search_path_row(path, SearchPathEntryKind::Exclusion, tr!("Excluded"))),
        );
    }
    rows.push(search_path_input_row(
        SearchPathEntryKind::Exclusion,
        &settings.exclusion_input,
        settings.picker_in_flight.is_some(),
    ));
    if let Some(notice) = path_picker_failure_notice(browser, SearchPathEntryKind::Exclusion) {
        rows.push(notice);
    }
    rows
}

fn path_picker_failure_notice(
    browser: &FileBrowser,
    kind: SearchPathEntryKind,
) -> Option<SettingsRow<'static>> {
    browser
        .search_service
        .path_settings
        .picker_failure
        .as_ref()
        .filter(|(failed_kind, _)| *failed_kind == kind)
        .map(|(_, message)| notice_row(RowNote::Error(message.clone())))
}

fn path_configuration_state_rows(browser: &FileBrowser) -> Vec<SettingsRow<'_>> {
    let settings = &browser.search_service.path_settings;
    if settings.apply_in_flight {
        return vec![status_notice(tr!("Applying search location changes..."))];
    }
    if let Some(message) = settings.failure.as_ref() {
        return vec![path_configuration_failure_row(message)];
    }
    let Some(status) = browser
        .search_service
        .confirmed_status
        .as_ref()
        .and_then(|service| service.index_status.as_ref())
        .map(|index| &index.path_configuration)
    else {
        return Vec::new();
    };
    match &status.phase {
        SearchPathConfigurationPhase::Ready => Vec::new(),
        SearchPathConfigurationPhase::Applying => {
            vec![status_notice(tr!("Applying search location changes..."))]
        }
        SearchPathConfigurationPhase::Failed { message } => {
            vec![path_configuration_failure_row(message)]
        }
    }
}

/// 搜索服务给的原话只作详情，外层一句译文（不翻原话，也不拿它来判断）。
fn path_configuration_failure_row(detail: &str) -> SettingsRow<'static> {
    control_row(
        tr!("Could not apply search locations: %1", detail),
        None,
        normal_button(readable_text(tr!("Retry")))
            .on_press(Message::SearchPathConfigurationRetryPressed),
    )
}

fn configured_root_status(browser: &FileBrowser, path: &std::path::Path) -> String {
    let Some(root) = browser
        .search_service
        .confirmed_status
        .as_ref()
        .and_then(|service| service.index_status.as_ref())
        .and_then(|index| {
            index
                .path_configuration
                .roots
                .iter()
                .find(|root| root.path == path)
        })
    else {
        return tr!("Waiting for status");
    };
    match &root.availability {
        SearchRootAvailability::Available => tr!("Available"),
        SearchRootAvailability::Unavailable { message } => tr!("Unavailable: %1", message),
        SearchRootAvailability::MountChanged { message } => tr!("Storage changed: %1", message),
    }
}

fn search_path_row<'a>(
    path: &'a std::path::Path,
    kind: SearchPathEntryKind,
    status: String,
) -> SettingsRow<'a> {
    let remove = tooltip(
        icon_button(themed_icon(
            IconSymbol::Trash,
            IconTone::Normal,
            ROW_ICON_SIZE,
        ))
        .on_press(Message::SearchPathEntryRemoved(kind, path.to_path_buf())),
        tooltip_bubble(tr!("Remove location")),
        iced::widget::tooltip::Position::Left,
    );
    control_row(
        format_middle_ellipsized_text(&path.to_string_lossy(), 72),
        Some(RowNote::Hint(status)),
        remove,
    )
}

/// 添加位置：回车或 ✓ 加进列表；右边也能用目录选择器选。
fn search_path_input_row(
    kind: SearchPathEntryKind,
    value: &str,
    picker_in_flight: bool,
) -> SettingsRow<'_> {
    let chooser = icon_button(themed_icon(
        IconSymbol::FolderOpen,
        IconTone::Normal,
        ROW_ICON_SIZE,
    ))
    .on_press_maybe(
        (!picker_in_flight).then_some(Message::SearchPathDirectoryChooserPressed(kind)),
    );
    let chooser: Element<'_, Message> = tooltip(
        chooser,
        tooltip_bubble(tr!("Choose directory")),
        iced::widget::tooltip::Position::Left,
    )
    .into();
    path_entry_row(EntryRow {
        title: tr!("Add a location"),
        saved: String::new(),
        draft: value,
        placeholder: tr!("Absolute path"),
        on_input: Box::new(move |value| Message::SearchPathInputChanged(kind, value)),
        submit: Message::SearchPathInputCommitted(kind),
        note: None,
        unit: None,
        trailing: vec![chooser],
    })
}

fn content_indexing_row(browser: &FileBrowser) -> SettingsRow<'static> {
    switch_row(
        tr!("Index File Contents"),
        Some(RowNote::Hint(tr!(
            "Maximum content extraction: %1",
            format_file_size(browser.user_config().search_max_extract_bytes)
        ))),
        browser.user_config().search_content_indexing_enabled,
        Message::SearchContentIndexingToggled,
    )
}

fn status_notice(message: String) -> SettingsRow<'static> {
    notice_row(RowNote::Hint(message))
}
