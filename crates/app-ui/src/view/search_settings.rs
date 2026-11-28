use std::fmt;

use file_search::{
    IndexHealth, IndexPhase, IndexedQueryAvailability, SearchPathConfigurationPhase,
    SearchRootAvailability, SearchServicePhase, SearchServiceStatus,
};
use iced::widget::Column;
use iced::{Element, Length};

use crate::app::FileBrowser;
use crate::appearance::muted_text_color;
use crate::formatting::{format_file_size, format_middle_ellipsized_text, format_system_time};
use crate::model::{
    Message, SearchEndpointState, SearchPathEntryKind, SearchServiceDiagnosticKind,
    SearchServiceIncident, SearchServiceIncidentState, SearchServiceRecoveryAction,
    SearchServiceRecoveryState,
};
use crate::shortcuts::ShortcutAction;
use crate::super_box::{BoxMode, FoundInColumns};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{
    dropdown, icon_button, normal_button, tooltip, tooltip_bubble, SegmentedChoice,
};
use bennu_theme::icons::IconSymbol;

use super::settings_group::{
    action_row, choice_row, control_row, custom_row, destructive_action_row, dropdown_row,
    expander_rows, label_row, notice_row, path_entry_row, settings_group, switch_row, value_row,
    EntryRow, RowNote, SettingsRow,
};
use super::{themed_icon, IconTone};
use bennu_theme::typography::{CAPTION_SIZE, SMALL_SIZE};

const ROW_ICON_SIZE: f32 = 14.0;

pub(super) fn search_settings_sections(browser: &FileBrowser) -> Vec<Element<'_, Message>> {
    vec![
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
        settings_group(tr!("Super Box"), None, super_box_rows(browser)),
        settings_group(tr!("Index status"), None, index_status_rows(browser)),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FoundInColumnsPickOption(FoundInColumns);

impl fmt::Display for FoundInColumnsPickOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0.label())
    }
}

/// 超级输入框打开时的模式（打开后 Shift+Tab 照样能切），以及多栏视图里怎么打开找到的文件。
fn super_box_rows(browser: &FileBrowser) -> Vec<SettingsRow<'static>> {
    let selected = browser.user_config().super_box_mode;
    let choices = BoxMode::DEFAULT_CHOICES
        .into_iter()
        .map(|mode| SegmentedChoice {
            label: mode.label(),
            selected: mode == selected,
            message: Some(Message::SuperBoxDefaultModeSelected(mode)),
            tooltip: None,
        })
        .collect();
    let key = browser
        .keymap()
        .keys(ShortcutAction::OpenSuperBox)
        .first()
        .map(|key| key.display_label());
    let hint = match key {
        Some(key) => tr!(
            "%1 opens the super box; Shift+Tab switches the mode while it is open.",
            key
        ),
        None => tr!("Shift+Tab switches the mode while the super box is open."),
    };
    vec![
        choice_row(
            tr!("Super Box Opens In"),
            Some(RowNote::Hint(hint)),
            choices,
        ),
        dropdown_row(
            tr!("Opening a Found File in Columns View"),
            Some(RowNote::Hint(tr!(
                "Other views always open its folder and select it."
            ))),
            dropdown(
                FoundInColumns::ALL.map(FoundInColumnsPickOption),
                Some(FoundInColumnsPickOption(
                    browser.user_config().super_box_found_in_columns,
                )),
                |selected| Message::SuperBoxFoundInColumnsSelected(selected.0),
            ),
        ),
    ]
}

/// 服务出错、正在检查时的提示一直露着；服务、进度、问题、恢复收进默认折叠的“详细状态”。
fn index_status_rows(browser: &FileBrowser) -> Vec<SettingsRow<'_>> {
    let mut rows = endpoint_notice_rows(&browser.search_service.endpoint);
    let details = browser.search_status_details_expanded.then(|| {
        let mut details = status_overview_rows(browser);
        details.extend(index_progress_rows(browser));
        details.extend(recent_issue_rows(browser));
        details.extend(service_recovery_rows(browser));
        details
    });
    rows.extend(expander_rows(
        tr!("Status details"),
        readable_text(service_summary_label(browser))
            .size(CAPTION_SIZE)
            .style(|theme: &iced::Theme| iced::widget::text::Style {
                color: Some(muted_text_color(theme)),
            }),
        Message::SearchStatusDetailsToggled,
        details,
    ));
    rows
}

/// 折叠时“详细状态”右边的一句话：服务现在怎么样。
fn service_summary_label(browser: &FileBrowser) -> String {
    match browser.search_service.confirmed_status.as_ref() {
        Some(status) => service_phase_label(&status.phase),
        None => endpoint_without_snapshot_label(&browser.search_service.endpoint),
    }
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

fn endpoint_notice_rows(endpoint: &SearchEndpointState) -> Vec<SettingsRow<'static>> {
    match endpoint {
        SearchEndpointState::Starting => vec![status_notice(tr!(
            "Checking the search service. Status will update automatically."
        ))],
        SearchEndpointState::Connected => Vec::new(),
        SearchEndpointState::Rechecking {
            consecutive_failures,
            ..
        } => vec![status_notice(tr!(
            "Connection is unstable. Rechecking automatically (%1/3); showing the last confirmed status.",
            consecutive_failures
        ))],
        SearchEndpointState::Unavailable { diagnostic } => {
            vec![diagnostic_notice(diagnostic.kind)]
        }
    }
}

fn status_overview_rows(browser: &FileBrowser) -> Vec<SettingsRow<'_>> {
    let service = &browser.search_service;
    let mut rows = Vec::new();
    if let Some(status) = service.confirmed_status.as_ref() {
        rows.extend(confirmed_status_summary_rows(status));
        if let Some(confirmed_at) = service.last_confirmed_at {
            rows.push(notice_row(RowNote::Hint(tr!(
                "Last confirmed: %1",
                format_system_time(confirmed_at)
            ))));
        }
    } else {
        rows.extend([
            value_row(
                tr!("Service"),
                endpoint_without_snapshot_label(&service.endpoint),
            ),
            value_row(tr!("Indexed search"), tr!("Waiting for service status")),
            value_row(tr!("Index maintenance"), tr!("Not initialized")),
        ]);
    }

    rows
}

fn confirmed_status_summary_rows(status: &SearchServiceStatus) -> Vec<SettingsRow<'static>> {
    vec![
        value_row(tr!("Service"), service_phase_label(&status.phase)),
        value_row(
            tr!("Indexed search"),
            query_availability_label(&status.query_availability),
        ),
        value_row(tr!("Index maintenance"), index_maintenance_label(status)),
    ]
}

fn service_phase_label(phase: &SearchServicePhase) -> String {
    match phase {
        SearchServicePhase::Starting => tr!("Starting"),
        SearchServicePhase::Ready => tr!("Running"),
        SearchServicePhase::Degraded { .. } => tr!("Needs attention"),
        SearchServicePhase::Failed { .. } => tr!("Unavailable"),
        SearchServicePhase::ShuttingDown => tr!("Stopping"),
    }
}

fn query_availability_label(availability: &IndexedQueryAvailability) -> String {
    match availability {
        IndexedQueryAvailability::Available => tr!("Available"),
        IndexedQueryAvailability::Unavailable { .. } => tr!("Temporarily unavailable"),
    }
}

fn index_maintenance_label(status: &SearchServiceStatus) -> String {
    let Some(index_status) = status.index_status.as_ref() else {
        return tr!("Not initialized");
    };
    match index_status.health {
        IndexHealth::Healthy => tr!("Healthy"),
        IndexHealth::Degraded { .. } => tr!("Needs attention"),
        IndexHealth::Error { .. } => tr!("Unavailable"),
    }
}

fn endpoint_without_snapshot_label(endpoint: &SearchEndpointState) -> String {
    match endpoint {
        SearchEndpointState::Starting => tr!("Checking"),
        SearchEndpointState::Connected => tr!("Running"),
        SearchEndpointState::Rechecking { .. } => tr!("Rechecking"),
        SearchEndpointState::Unavailable { .. } => tr!("Unavailable"),
    }
}

fn diagnostic_notice(kind: SearchServiceDiagnosticKind) -> SettingsRow<'static> {
    label_row(
        diagnostic_title(kind),
        Some(RowNote::Hint(diagnostic_recommendation(kind))),
    )
}

fn status_notice(message: String) -> SettingsRow<'static> {
    notice_row(RowNote::Hint(message))
}

fn index_progress_rows(browser: &FileBrowser) -> Vec<SettingsRow<'_>> {
    let Some(status) = browser.search_service.confirmed_status.as_ref() else {
        return vec![status_notice(tr!(
            "Index progress will appear after the service responds."
        ))];
    };
    let Some(index_status) = status.index_status.as_ref() else {
        return vec![status_notice(tr!(
            "The index has not been initialized yet."
        ))];
    };

    let mut rows = vec![
        value_row(tr!("Index phase"), index_phase_label(&index_status.phase)),
        value_row(
            tr!("Indexed items"),
            format_count(index_status.visible_indexed_files),
        ),
    ];
    match &index_status.phase {
        IndexPhase::Checking {
            checked_entries,
            changed_entries,
        } => {
            rows.push(value_row(
                tr!("Checked items"),
                format_count(*checked_entries),
            ));
            rows.push(value_row(
                tr!("Changed items"),
                format_count(*changed_entries),
            ));
        }
        IndexPhase::Crawling {
            scanned_entries,
            current_scope,
        } => {
            rows.push(value_row(
                tr!("Scanned items"),
                format_count(*scanned_entries),
            ));
            rows.push(value_row(
                tr!("Current location"),
                current_scope.to_string_lossy().into_owned(),
            ));
        }
        IndexPhase::Applying { pending_mutations } => rows.push(value_row(
            tr!("Pending changes"),
            format_count(*pending_mutations),
        )),
        IndexPhase::Starting | IndexPhase::Complete | IndexPhase::Failed { .. } => {}
    }
    rows
}

fn index_phase_label(phase: &IndexPhase) -> String {
    match phase {
        IndexPhase::Starting => tr!("Starting"),
        IndexPhase::Checking { .. } => tr!("Checking existing files"),
        IndexPhase::Crawling { .. } => tr!("Scanning files"),
        IndexPhase::Applying { .. } => tr!("Applying changes"),
        IndexPhase::Complete => tr!("Up to date"),
        IndexPhase::Failed { .. } => tr!("Failed"),
    }
}

fn recent_issue_rows(browser: &FileBrowser) -> Vec<SettingsRow<'_>> {
    if browser.search_service.incidents.is_empty() {
        return vec![status_notice(tr!(
            "No search service issues detected during this app session."
        ))];
    }

    browser
        .search_service
        .incidents
        .iter()
        .map(issue_row)
        .collect()
}

fn issue_row(incident: &SearchServiceIncident) -> SettingsRow<'_> {
    let state_label = match incident.state {
        SearchServiceIncidentState::Current => tr!("Current issue"),
        SearchServiceIncidentState::Recovered => tr!("Recovered"),
    };
    let occurrence_label = if incident.occurrence_count == 1 {
        tr!("Occurred once")
    } else {
        tr!("Occurred %1 times", incident.occurrence_count)
    };
    let metadata = tr!(
        "%1 · %2 · First: %3 · Latest: %4",
        state_label,
        occurrence_label,
        format_system_time(incident.first_seen),
        format_system_time(incident.last_seen)
    );
    let detail_button_label = if incident.technical_detail_expanded {
        tr!("Hide technical details")
    } else {
        tr!("Show technical details")
    };
    let detail_button = normal_button(readable_text(detail_button_label))
        .on_press(Message::SearchServiceIncidentDetailsToggled(incident.kind));

    let mut content = Column::new()
        .spacing(4)
        .width(Length::Fill)
        .push(readable_text(diagnostic_title(incident.kind)))
        .push(readable_text(diagnostic_recommendation(incident.kind)).size(CAPTION_SIZE))
        .push(readable_text(metadata).size(SMALL_SIZE))
        .push(detail_button);

    if incident.technical_detail_expanded {
        let copy_button = normal_button(readable_text(tr!("Copy technical details"))).on_press(
            Message::SearchServiceIncidentDetailsCopyRequested(incident.kind),
        );
        content = content
            .push(
                readable_text(incident.technical_detail.clone())
                    .size(SMALL_SIZE)
                    .width(Length::Fill),
            )
            .push(copy_button);
    }

    custom_row(content)
}

fn service_recovery_rows(browser: &FileBrowser) -> Vec<SettingsRow<'static>> {
    let recovery = &browser.search_service.recovery;
    // 恢复进行中两行都不可点。
    let idle = |message: Message| (!recovery.is_running()).then_some(message);
    let restart_row = action_row(
        tr!("Restart Index Service"),
        Some(RowNote::Hint(tr!(
            "Gracefully stop and restart the managed service."
        ))),
        idle(Message::SearchServiceRestartRequested),
    );
    let force_restart_row = if *recovery == SearchServiceRecoveryState::ConfirmingForceRestart {
        destructive_action_row(
            tr!("Click Again to Force Restart"),
            Some(RowNote::Hint(tr!(
                "Current indexing work will stop. Index data and settings will be kept."
            ))),
            idle(Message::SearchServiceForceRestartPressed),
        )
    } else {
        action_row(
            tr!("Force Restart"),
            Some(RowNote::Hint(tr!(
                "Use only when the managed service is unresponsive."
            ))),
            idle(Message::SearchServiceForceRestartPressed),
        )
    };

    let mut rows = vec![restart_row, force_restart_row];
    if let Some(status_text) = recovery_status_text(recovery) {
        rows.push(status_notice(status_text));
    }
    rows
}

fn recovery_status_text(state: &SearchServiceRecoveryState) -> Option<String> {
    match state {
        SearchServiceRecoveryState::Idle | SearchServiceRecoveryState::ConfirmingForceRestart => {
            None
        }
        SearchServiceRecoveryState::Running(SearchServiceRecoveryAction::Restart) => {
            Some(tr!("Restarting index service..."))
        }
        SearchServiceRecoveryState::Running(SearchServiceRecoveryAction::ForceRestart) => {
            Some(tr!("Force restarting index service..."))
        }
        SearchServiceRecoveryState::Succeeded(SearchServiceRecoveryAction::Restart) => {
            Some(tr!("Index service restarted successfully."))
        }
        SearchServiceRecoveryState::Succeeded(SearchServiceRecoveryAction::ForceRestart) => {
            Some(tr!("Index service force restarted successfully."))
        }
        SearchServiceRecoveryState::Failed { .. } => Some(tr!(
            "Index service restart failed. The issue above has the technical details."
        )),
    }
}

fn diagnostic_title(kind: SearchServiceDiagnosticKind) -> String {
    match kind {
        SearchServiceDiagnosticKind::EndpointTimedOut => tr!("Search service response is delayed"),
        SearchServiceDiagnosticKind::EndpointUnavailable => tr!("Cannot reach the search service"),
        SearchServiceDiagnosticKind::ServiceChanging => tr!("Search service is changing"),
        SearchServiceDiagnosticKind::ServiceUnverified => tr!("Cannot verify the search service"),
        SearchServiceDiagnosticKind::EndpointInvalid => {
            tr!("Search service connection is inconsistent")
        }
        SearchServiceDiagnosticKind::ComponentIncompatible => {
            tr!("Search service components do not match")
        }
        SearchServiceDiagnosticKind::RecoveryFailed => tr!("Could not restart the search service"),
        SearchServiceDiagnosticKind::ServiceDegraded => tr!("Search service needs attention"),
        SearchServiceDiagnosticKind::ServiceFailed => tr!("Search service stopped working"),
        SearchServiceDiagnosticKind::IndexedQueriesUnavailable => {
            tr!("Indexed search is temporarily unavailable")
        }
        SearchServiceDiagnosticKind::IndexFailed => tr!("Index update failed"),
        SearchServiceDiagnosticKind::IndexMaintenanceDegraded => {
            tr!("Index maintenance needs attention")
        }
        SearchServiceDiagnosticKind::IndexMaintenanceFailed => tr!("Index maintenance stopped"),
    }
}

fn diagnostic_recommendation(kind: SearchServiceDiagnosticKind) -> String {
    match kind {
        SearchServiceDiagnosticKind::EndpointTimedOut
        | SearchServiceDiagnosticKind::EndpointUnavailable
        | SearchServiceDiagnosticKind::ServiceChanging => tr!(
            "Wait for automatic rechecking. If the problem continues, restart the index service."
        ),
        SearchServiceDiagnosticKind::ServiceUnverified => tr!(
            "Review the technical details. Restart the index service if the problem continues."
        ),
        SearchServiceDiagnosticKind::EndpointInvalid => {
            tr!("Restart the index service to establish a verified connection.")
        }
        SearchServiceDiagnosticKind::ComponentIncompatible => {
            tr!("Reinstall the search components from the current Bennu package.")
        }
        SearchServiceDiagnosticKind::RecoveryFailed => tr!(
            "Review the technical details. Use force restart only if the service remains unresponsive."
        ),
        SearchServiceDiagnosticKind::ServiceDegraded
        | SearchServiceDiagnosticKind::IndexedQueriesUnavailable
        | SearchServiceDiagnosticKind::IndexMaintenanceDegraded => {
            tr!("Search may use a slower fallback while the service recovers.")
        }
        SearchServiceDiagnosticKind::ServiceFailed
        | SearchServiceDiagnosticKind::IndexFailed
        | SearchServiceDiagnosticKind::IndexMaintenanceFailed => {
            tr!("Restart the index service. Existing index data and settings will be kept.")
        }
    }
}

fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let bytes = digits.as_bytes();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 && (bytes.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(*byte as char);
    }
    grouped
}

#[cfg(test)]
mod tests {
    use file_search::{IndexedQueryAvailability, SearchServicePhase, SearchServiceStatus};

    use super::*;
    use crate::config;
    use crate::model::SearchServiceState;

    #[test]
    fn diagnostic_copy_uses_stable_user_facing_text() {
        assert_eq!(
            diagnostic_title(SearchServiceDiagnosticKind::EndpointTimedOut),
            "Search service response is delayed"
        );
        assert!(
            diagnostic_recommendation(SearchServiceDiagnosticKind::ComponentIncompatible)
                .contains("Reinstall")
        );
    }

    #[test]
    fn count_formatting_groups_large_index_totals() {
        assert_eq!(format_count(98_765), "98,765");
    }

    #[test]
    fn routine_background_refresh_does_not_change_overview_row_count() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        browser.search_service = SearchServiceState::new();
        let initial_request = browser.search_service.begin_initial_status_request();
        browser.search_service.accept_status_request(
            initial_request,
            Ok(SearchServiceStatus {
                phase: SearchServicePhase::Ready,
                query_availability: IndexedQueryAvailability::Available,
                index_status: None,
            }),
        );
        let settled_row_count = status_overview_rows(&browser).len();

        let refresh_request = browser.search_service.request_status_refresh();

        assert!(refresh_request.is_some());
        assert_eq!(status_overview_rows(&browser).len(), settled_row_count);
    }
}
