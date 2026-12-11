//! 设置「索引」页：总开关、状态卡片、出过的问题、索引哪些位置、排除哪些位置、变化最多的文件夹、
//! 索引不索引文件内容。
//! 关着索引时只有总开关。

use file_search::config::MAX_EXTRACT_BYTES;
use file_search::{SearchPathConfigurationPhase, SearchRootAvailability};
use iced::{Element, Length};

use crate::app::FileBrowser;
use crate::formatting::{format_file_size, format_middle_ellipsized_text};
use crate::model::{IndexPower, Message, SearchPathEntryKind, SearchServiceState};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{
    destructive_button, icon_button, normal_button, tooltip, tooltip_bubble,
};
use bennu_theme::icons::IconSymbol;

use super::dialog::Dialog;
use super::index_status_card::{index_status_card, issue_history_rows};
use super::settings_group::{
    control_row, notice_row, path_entry_row, settings_card, settings_group, switch_row, EntryRow,
    RowNote, SettingsRow,
};
use super::{themed_icon, IconTone};

const ROW_ICON_SIZE: f32 = 14.0;

pub(super) fn index_settings_sections(browser: &FileBrowser) -> Vec<Element<'_, Message>> {
    let service = &browser.search_service;
    let switch = settings_card(vec![index_switch_row(service)]);
    if service.is_off() {
        return vec![switch];
    }
    let mut sections = vec![switch, index_status_card(service, &browser.home_dir)];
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
        busiest_folders_group(browser),
        settings_group(
            tr!("Content indexing"),
            None,
            vec![content_indexing_row(browser)],
        ),
    ]);
    sections
}

fn index_switch_row(service: &SearchServiceState) -> SettingsRow<'static> {
    let (is_on, note) = match &service.power {
        IndexPower::On | IndexPower::ConfirmingTurnOff => (true, None),
        IndexPower::TurningOff => (
            false,
            Some(RowNote::Hint(tr!(
                "Stopping the index service and deleting the index..."
            ))),
        ),
        IndexPower::Off {
            turn_off_failure: None,
        } => (
            false,
            Some(RowNote::Hint(tr!(
                "Search only looks in the current folder and its subfolders."
            ))),
        ),
        IndexPower::Off {
            turn_off_failure: Some(error),
        } => (
            false,
            Some(RowNote::Error(tr!(
                "Indexing is off, but turning it off did not finish: %1",
                error
            ))),
        ),
    };
    switch_row(
        tr!("Enable Indexing"),
        note,
        is_on,
        Message::SearchIndexSwitchPressed,
    )
}

/// 关之前说清楚少了什么，免得关了以后当成出错来报。
pub(super) fn turn_off_index_dialog() -> Element<'static, Message> {
    Dialog::new(
        tr!("Turn Off Indexing?"),
        readable_text(tr!(
            "The background index service stops and won't start again, and the index built so far is deleted.\n\nWhile indexing is off:\n• Search only looks in the current folder and its subfolders\n• The Super Box, smart folders and “All indexed locations” find nothing\n• The sidebar no longer lists tags, and opening a tag finds no files\n\nTurning it back on builds the index from scratch."
        ))
        .width(Length::Fill),
    )
    .actions(vec![
        normal_button(readable_text(tr!("Cancel")))
            .on_press(Message::SearchIndexTurnOffCanceled)
            .into(),
        destructive_button(readable_text(tr!("Turn Off Indexing")))
            .on_press(Message::SearchIndexTurnOffConfirmed)
            .into(),
    ])
    .into()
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

/// 服务这次启动以来文件变化交给索引处理最多的文件夹，帮用户看出哪些一直在写的值得排除。
fn busiest_folders_group(browser: &FileBrowser) -> Element<'_, Message> {
    let (description, rows) = match &browser.search_service.busiest_directories {
        None => (None, vec![status_notice(tr!("Loading busiest folders..."))]),
        Some(Err(detail)) => (
            None,
            vec![status_notice(tr!(
                "Could not read the busiest folders: %1",
                detail
            ))],
        ),
        Some(Ok(busiest)) => {
            let since =
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(busiest.since_unix_seconds);
            let path_settings = &browser.search_service.path_settings;
            let mut rows = busiest
                .directories
                .iter()
                .filter(|busy| path_settings.offers_busy_folder(&busy.path))
                .map(busy_folder_row)
                .collect::<Vec<_>>();
            if rows.is_empty() {
                rows.push(status_notice(tr!("No changes yet")));
            }
            let description = tr!(
                "Changes the index handled since %1. Excluding folders you never search saves this work.",
                crate::formatting::format_system_time(since)
            );
            (Some(description), rows)
        }
    };
    settings_group(tr!("Busiest folders"), description, rows)
}

fn busy_folder_row(busy: &file_search::BusyDirectory) -> SettingsRow<'_> {
    control_row(
        format_middle_ellipsized_text(&busy.path.to_string_lossy(), 72),
        Some(RowNote::Hint(tr!("%1 changes", busy.changes))),
        normal_button(readable_text(tr!("Exclude")))
            .on_press(Message::BusyFolderExcluded(busy.path.clone())),
    )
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
        return vec![status_notice(tr!("Applying index settings..."))];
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
            vec![status_notice(tr!("Applying index settings..."))]
        }
        SearchPathConfigurationPhase::Failed { message } => {
            vec![path_configuration_failure_row(message)]
        }
    }
}

/// 搜索服务给的原话只作详情，外层一句译文（不翻原话，也不拿它来判断）。
fn path_configuration_failure_row(detail: &str) -> SettingsRow<'static> {
    control_row(
        tr!("Could not apply index settings: %1", detail),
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

/// 开关在服务的索引配置里，读到之前不能点：点了也没有版本号可以对。
fn content_indexing_row(browser: &FileBrowser) -> SettingsRow<'static> {
    let settings = &browser.search_service.path_settings;
    if settings.confirmed.is_none() {
        return status_notice(tr!("Loading index settings..."));
    }
    switch_row(
        tr!("Index File Contents"),
        Some(RowNote::Hint(tr!(
            "Maximum content extraction: %1",
            format_file_size(MAX_EXTRACT_BYTES)
        ))),
        settings.draft.content_indexing_enabled,
        Message::SearchContentIndexingToggled,
    )
}

fn status_notice(message: String) -> SettingsRow<'static> {
    notice_row(RowNote::Hint(message))
}
