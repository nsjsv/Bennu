//! 设置「索引」页最上面的状态卡片：左边一个圆环（在忙时转圈、好了打勾、有问题是警告），
//! 旁边是大号的已索引文件数和一句话状态，右边是重启按钮；在索引时底下一行是正在索引的目录。
//! 设置页每秒刷新一次状态：卡片的组成只随状态变，刷新本身不增减行。

use std::path::Path;

use file_search::{IndexPhase, SearchServicePhase};
use iced::widget::text::Wrapping;
use iced::widget::{container, row, svg, Column};
use iced::{Alignment, Border, Color, Element, Length, Theme};

use crate::appearance::muted_text_color;
use crate::formatting::{format_middle_ellipsized_text, format_system_time};
use crate::model::{
    Message, SearchEndpointState, SearchServiceDiagnosticKind, SearchServiceIncident,
    SearchServiceIncidentState, SearchServiceRecoveryAction, SearchServiceRecoveryState,
    SearchServiceState,
};
use crate::search_result_text::home_relative_text;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{destructive_button, normal_button, spinner};
use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};
use bennu_theme::typography::{BOLD, CAPTION_SIZE, SMALL_SIZE};
use bennu_theme::ui_colors;

use super::settings_group::{custom_row, notice_row, settings_card, RowNote, SettingsRow};

/// 圆环的边长；线宽和转圈一样按直径的 3/28。
const RING_SIZE: f32 = 36.0;
const RING_STROKE: f32 = RING_SIZE * 3.0 / 28.0;
const RING_ICON_SIZE: f32 = 18.0;
const COUNT_SIZE: f32 = 24.0;
const FOOTER_ICON_SIZE: f32 = 14.0;
/// 正在索引的目录只占一行：太长从中间省略，卡片高度不随目录变。按字数算，中文字宽一倍，
/// 所以取设置页最窄时也放得下的长度。
const DIRECTORY_MAX_CHARS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusIndicator {
    Busy,
    UpToDate,
    Attention,
}

#[derive(Debug, PartialEq, Eq)]
struct IndexStatusLine {
    indicator: StatusIndicator,
    title: String,
    detail: Option<String>,
    current_directory: Option<String>,
    indexed_files: Option<u64>,
}

impl IndexStatusLine {
    fn busy(title: String) -> Self {
        Self {
            indicator: StatusIndicator::Busy,
            title,
            detail: None,
            current_directory: None,
            indexed_files: None,
        }
    }

    fn attention(kind: SearchServiceDiagnosticKind) -> Self {
        Self {
            indicator: StatusIndicator::Attention,
            title: diagnostic_title(kind),
            detail: Some(diagnostic_recommendation(kind)),
            current_directory: None,
            indexed_files: None,
        }
    }
}

pub(super) fn index_status_card<'a>(
    service: &'a SearchServiceState,
    home: &Path,
) -> Element<'a, Message> {
    let line = index_status_line(service, home);
    let indicator = line.indicator;
    let mut text = Column::new().spacing(2).width(Length::Fill);
    // 在忙时进度跟在状态后面；有问题时建议另起一行。
    let summary = match &line.detail {
        Some(detail) if indicator == StatusIndicator::Busy => {
            format!("{} · {detail}", line.title)
        }
        _ => line.title,
    };
    match line.indexed_files {
        Some(indexed_files) => {
            text = text
                .push(
                    row![
                        readable_text(format_count(indexed_files))
                            .size(COUNT_SIZE)
                            .font(BOLD),
                        readable_text(tr!("files indexed")).style(muted_text_style),
                    ]
                    .spacing(6)
                    .align_y(Alignment::End),
                )
                .push(status_text(summary, indicator));
        }
        None => text = text.push(readable_text(summary)),
    }
    if indicator == StatusIndicator::Attention {
        if let Some(recommendation) = line.detail {
            text = text.push(
                readable_text(recommendation)
                    .size(CAPTION_SIZE)
                    .style(muted_text_style),
            );
        }
    }
    let header = row![status_ring(indicator), text, recovery_buttons(service)]
        .spacing(16)
        .align_y(Alignment::Center);

    let mut rows = vec![custom_row(container(header).padding([8, 0]))];
    if let Some(directory) = line.current_directory {
        rows.push(custom_row(
            row![
                themed_icon(IconSymbol::FolderOpen, IconTone::Muted, FOOTER_ICON_SIZE),
                readable_text(directory)
                    .size(CAPTION_SIZE)
                    .wrapping(Wrapping::None)
                    .style(muted_text_style),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ));
    }
    if let Some(note) = recovery_note(&service.recovery) {
        rows.push(notice_row(note));
    }
    settings_card(rows)
}

/// 数字下面那句状态：有问题时用警告色。
fn status_text(summary: String, indicator: StatusIndicator) -> Element<'static, Message> {
    readable_text(summary)
        .size(CAPTION_SIZE)
        .style(move |theme: &Theme| iced::widget::text::Style {
            color: Some(match indicator {
                StatusIndicator::Attention => ui_colors(theme).tertiary,
                StatusIndicator::Busy | StatusIndicator::UpToDate => muted_text_color(theme),
            }),
        })
        .into()
}

/// 有过问题才有：每条问题一行，带技术详情。
pub(super) fn issue_history_rows(service: &SearchServiceState) -> Vec<SettingsRow<'_>> {
    service.incidents.iter().map(issue_row).collect()
}

/// 先说挡住索引的事（连不上、在重启、服务报的问题），都没有才说索引在做什么。
fn index_status_line(service: &SearchServiceState, home: &Path) -> IndexStatusLine {
    if let SearchEndpointState::Unavailable { diagnostic } = &service.endpoint {
        return IndexStatusLine::attention(diagnostic.kind);
    }
    if let SearchServiceRecoveryState::Running(action) = service.recovery {
        return IndexStatusLine::busy(recovery_running_text(action));
    }
    let Some(status) = service.confirmed_status.as_ref() else {
        return IndexStatusLine::busy(tr!("Connecting to the search service"));
    };
    let index_status = status.index_status.as_ref();
    let mut line = match service.current_status_issue() {
        Some(kind) => IndexStatusLine::attention(kind),
        None => match (&status.phase, index_status.map(|index| &index.phase)) {
            (SearchServicePhase::Starting, _) => {
                IndexStatusLine::busy(tr!("Search service is starting"))
            }
            (SearchServicePhase::ShuttingDown, _) => {
                IndexStatusLine::busy(tr!("Search service is stopping"))
            }
            (_, None) => IndexStatusLine::busy(tr!("Preparing the index")),
            (_, Some(IndexPhase::Starting)) => IndexStatusLine::busy(tr!("Checking the index")),
            (
                _,
                Some(IndexPhase::Updating {
                    examined_entries,
                    current_directory,
                }),
            ) => IndexStatusLine {
                detail: Some(tr!(
                    "%1 items checked so far",
                    format_count(*examined_entries)
                )),
                current_directory: Some(format_middle_ellipsized_text(
                    &home_relative_text(current_directory, home),
                    DIRECTORY_MAX_CHARS,
                )),
                ..IndexStatusLine::busy(tr!("Updating the index"))
            },
            (_, Some(IndexPhase::Complete)) => IndexStatusLine {
                indicator: StatusIndicator::UpToDate,
                title: tr!("Index is up to date"),
                detail: None,
                current_directory: None,
                indexed_files: None,
            },
            (_, Some(IndexPhase::Failed { .. })) => {
                IndexStatusLine::attention(SearchServiceDiagnosticKind::IndexFailed)
            }
        },
    };
    line.indexed_files = index_status.map(|index| index.visible_indexed_files);
    if let SearchEndpointState::Rechecking {
        consecutive_failures,
        ..
    } = service.endpoint
    {
        line.detail = Some(tr!(
            "Connection is unstable; rechecking (%1/3)",
            consecutive_failures
        ));
    }
    line
}

/// 在忙时转圈；好了、有问题时是同样大小的圆环里一个图标，切换时卡片不跳。
fn status_ring(indicator: StatusIndicator) -> Element<'static, Message> {
    let symbol = match indicator {
        StatusIndicator::Busy => return spinner(RING_SIZE),
        StatusIndicator::UpToDate => IconSymbol::Check,
        StatusIndicator::Attention => IconSymbol::TriangleAlert,
    };
    let icon = themed_icon(symbol, IconTone::Normal, RING_ICON_SIZE).style(
        move |theme: &Theme, _status| svg::Style {
            color: Some(indicator_color(theme, indicator)),
        },
    );
    container(icon)
        .center(Length::Fixed(RING_SIZE))
        .style(move |theme: &Theme| container::Style {
            border: Border {
                color: indicator_color(theme, indicator),
                width: RING_STROKE,
                radius: (RING_SIZE / 2.0).into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn indicator_color(theme: &Theme, indicator: StatusIndicator) -> Color {
    let colors = ui_colors(theme);
    match indicator {
        StatusIndicator::Busy | StatusIndicator::UpToDate => colors.primary,
        StatusIndicator::Attention => colors.tertiary,
    }
}

/// 普通重启一直在；强制重启要先点一次确认，只在服务没响应、普通重启失败时露出来。
fn recovery_buttons(service: &SearchServiceState) -> Element<'static, Message> {
    let idle = |message: Message| (!service.recovery.is_running()).then_some(message);
    let restart = normal_button(readable_text(tr!("Restart Index Service")))
        .on_press_maybe(idle(Message::SearchServiceRestartRequested));
    let force_restart = match force_restart_offer(service) {
        ForceRestartOffer::Hidden => None,
        ForceRestartOffer::Offered => Some(
            normal_button(readable_text(tr!("Force Restart")))
                .on_press_maybe(idle(Message::SearchServiceForceRestartPressed)),
        ),
        ForceRestartOffer::Confirming => Some(
            destructive_button(readable_text(tr!("Click Again to Force Restart")))
                .on_press(Message::SearchServiceForceRestartPressed),
        ),
    };
    row![restart].push(force_restart).spacing(8).into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForceRestartOffer {
    Hidden,
    Offered,
    Confirming,
}

fn force_restart_offer(service: &SearchServiceState) -> ForceRestartOffer {
    let unresponsive = matches!(
        service.endpoint,
        SearchEndpointState::Rechecking { .. } | SearchEndpointState::Unavailable { .. }
    );
    match service.recovery {
        SearchServiceRecoveryState::ConfirmingForceRestart => ForceRestartOffer::Confirming,
        SearchServiceRecoveryState::Failed { .. }
        | SearchServiceRecoveryState::Running(SearchServiceRecoveryAction::ForceRestart) => {
            ForceRestartOffer::Offered
        }
        _ if unresponsive => ForceRestartOffer::Offered,
        _ => ForceRestartOffer::Hidden,
    }
}

/// 卡片底下的一句话：确认强制重启时说后果，重启做完说结果；平时不占地方。
fn recovery_note(state: &SearchServiceRecoveryState) -> Option<RowNote> {
    match state {
        SearchServiceRecoveryState::Idle | SearchServiceRecoveryState::Running(_) => None,
        SearchServiceRecoveryState::ConfirmingForceRestart => Some(RowNote::Hint(tr!(
            "Current indexing work will stop. Index data and settings will be kept."
        ))),
        SearchServiceRecoveryState::Succeeded(SearchServiceRecoveryAction::Restart) => {
            Some(RowNote::Hint(tr!("Index service restarted successfully.")))
        }
        SearchServiceRecoveryState::Succeeded(SearchServiceRecoveryAction::ForceRestart) => Some(
            RowNote::Hint(tr!("Index service force restarted successfully.")),
        ),
        SearchServiceRecoveryState::Failed { .. } => Some(RowNote::Error(tr!(
            "Restart failed. The issue history has the technical details."
        ))),
    }
}

fn muted_text_style(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(muted_text_color(theme)),
    }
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

fn recovery_running_text(action: SearchServiceRecoveryAction) -> String {
    match action {
        SearchServiceRecoveryAction::Restart => tr!("Restarting index service..."),
        SearchServiceRecoveryAction::ForceRestart => tr!("Force restarting index service..."),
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
#[path = "index_status_card_tests.rs"]
mod tests;
