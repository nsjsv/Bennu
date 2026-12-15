//! 「索引」页最上面的状态：左边一个圆环（在忙时转圈、好了打勾、有问题是警告），旁边是大号的已索引
//! 文件数和一句话状态，右边是重启按钮；在索引时底下一行是正在索引的目录。还有出过的问题。
//! 设置页每秒刷新一次状态：这一块的组成只随状态变，刷新本身不增减行。

use std::path::Path;

use bennu_theme::icons::IconSymbol;
use file_search::{IndexPhase, SearchServicePhase};
use tondo_ui::{
    button, column, container, icon, paragraph, progress_ring, row, text, Align, Corner, Edges,
    Element, TextSize, Tone,
};

use super::app::SettingsApp;
use super::page::{notice, Note};
use crate::formatting::{format_middle_ellipsized_text, format_system_time};
use crate::model::{
    Message, SearchEndpointState, SearchServiceDiagnosticKind, SearchServiceIncident,
    SearchServiceIncidentState, SearchServiceRecoveryAction, SearchServiceRecoveryState,
    SearchServiceState,
};
use crate::search_result_text::home_relative_text;

/// 圆环的直径、线宽，里面图标的大小（逻辑像素）。
const RING_SIZE: f32 = 36.0;
const RING_STROKE: f32 = 3.0;
const RING_ICON_SIZE: f32 = 18.0;
/// 正在索引的目录只占一行：太长从中间省略，这一块的高度不随目录变。按字数算，中文字宽一倍，
/// 所以取设置页最窄时也放得下的长度。
const DIRECTORY_MAX_CHARS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusIndicator {
    Busy,
    UpToDate,
    Attention,
}

#[derive(Debug, Clone, PartialEq, Eq)]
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

/// 状态那一块要显示的。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StatusCard {
    line: IndexStatusLine,
    /// 重启在跑时两个重启按钮都点不了。
    idle: bool,
    force_restart: ForceRestartOffer,
    note: Option<Note>,
}

impl StatusCard {
    pub(super) fn of(service: &SearchServiceState, home: &Path) -> Self {
        Self {
            line: index_status_line(service, home),
            idle: !service.recovery.is_running(),
            force_restart: force_restart_offer(service),
            note: recovery_note(&service.recovery),
        }
    }

    pub(super) fn view(&self, app: &SettingsApp) -> Element<SettingsApp> {
        let line = &self.line;
        let indicator = line.indicator;
        // 在忙时进度跟在状态后面；有问题时建议另起一行。
        let summary = match &line.detail {
            Some(detail) if indicator == StatusIndicator::Busy => {
                format!("{} · {detail}", line.title)
            }
            _ => line.title.clone(),
        };
        let mut words: Vec<Element<SettingsApp>> = Vec::new();
        match line.indexed_files {
            Some(indexed_files) => {
                words.push(
                    row![
                        text(format_count(indexed_files)).size(TextSize::Display),
                        text(tr!("files indexed")).tone(Tone::Muted),
                    ]
                    .gap(8.0)
                    .align(Align::End)
                    .into(),
                );
                let tone = match indicator {
                    StatusIndicator::Attention => Tone::Danger,
                    StatusIndicator::Busy | StatusIndicator::UpToDate => Tone::Muted,
                };
                words.push(
                    paragraph(summary)
                        .size(TextSize::Caption)
                        .tone(tone)
                        .width(tondo_ui::fill())
                        .into(),
                );
            }
            None => words.push(paragraph(summary).width(tondo_ui::fill()).into()),
        }
        if let (StatusIndicator::Attention, Some(recommendation)) = (indicator, &line.detail) {
            words.push(
                paragraph(recommendation.clone())
                    .size(TextSize::Caption)
                    .tone(Tone::Muted)
                    .width(tondo_ui::fill())
                    .into(),
            );
        }
        let mut parts: Vec<Element<SettingsApp>> = vec![row![
            status_ring(app, indicator),
            column(words).gap(2.0).width(tondo_ui::fill()),
            self.buttons(),
        ]
        .gap(16.0)
        .align(Align::Center)
        .width(tondo_ui::fill())
        .into()];
        if let Some(directory) = &line.current_directory {
            parts.push(
                row![
                    icon(app.symbol(IconSymbol::FolderOpen))
                        .size(14.0)
                        .tone(Tone::Muted),
                    text(directory.clone())
                        .size(TextSize::Caption)
                        .tone(Tone::Muted),
                ]
                .gap(8.0)
                .align(Align::Center)
                .padding(Edges {
                    left: (RING_SIZE - 14.0) / 2.0,
                    ..Edges::ZERO
                })
                .into(),
            );
        }
        parts.extend(self.note.clone().map(notice));
        column(parts)
            .gap(10.0)
            .padding(Edges {
                top: 8.0,
                bottom: 8.0,
                ..Edges::ZERO
            })
            .width(tondo_ui::fill())
            .into()
    }

    /// 普通重启一直在；强制重启要先点一次确认，只在服务没响应、普通重启失败时露出来。
    fn buttons(&self) -> Element<SettingsApp> {
        let mut restart = button(tr!("Restart Index Service"));
        if self.idle {
            restart = restart.on_press(|app: &mut SettingsApp| {
                app.send(Message::SearchServiceRestartRequested);
            });
        }
        let mut buttons: Vec<Element<SettingsApp>> = vec![restart.into()];
        let press = |app: &mut SettingsApp| app.send(Message::SearchServiceForceRestartPressed);
        match self.force_restart {
            ForceRestartOffer::Hidden => {}
            ForceRestartOffer::Offered => {
                let force = button(tr!("Force Restart"));
                buttons.push(match self.idle {
                    true => force.on_press(press).into(),
                    false => force.into(),
                });
            }
            ForceRestartOffer::Confirming => buttons.push(
                button(tr!("Click Again to Force Restart"))
                    .danger()
                    .on_press(press)
                    .into(),
            ),
        }
        row(buttons).gap(8.0).into()
    }
}

/// 在忙时转圈；好了、有问题时是同样大小的圆环里一个图标，换的时候这一块不跳。
fn status_ring(app: &SettingsApp, indicator: StatusIndicator) -> Element<SettingsApp> {
    let (symbol, tone) = match indicator {
        StatusIndicator::Busy => return progress_ring(None).size(RING_SIZE).into(),
        StatusIndicator::UpToDate => (IconSymbol::Check, Tone::Accent),
        StatusIndicator::Attention => (IconSymbol::TriangleAlert, Tone::Danger),
    };
    container(icon(app.symbol(symbol)).size(RING_ICON_SIZE).tone(tone))
        .align_x(Align::Center)
        .align_y(Align::Center)
        .border(tone, RING_STROKE)
        .corner(Corner::Round)
        .width(RING_SIZE)
        .height(RING_SIZE)
        .into()
}

/// 出过的一个问题：现在还有没有、出了几次、什么时候；技术详情点开才有。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Issue {
    kind: SearchServiceDiagnosticKind,
    title: String,
    recommendation: String,
    metadata: String,
    detail: Option<String>,
}

/// 有过问题才有：每条问题一段，带技术详情。
pub(super) fn issues(service: &SearchServiceState) -> Vec<Issue> {
    service.incidents.iter().map(Issue::of).collect()
}

impl Issue {
    fn of(incident: &SearchServiceIncident) -> Self {
        let state_label = match incident.state {
            SearchServiceIncidentState::Current => tr!("Current issue"),
            SearchServiceIncidentState::Recovered => tr!("Recovered"),
        };
        let occurrence_label = if incident.occurrence_count == 1 {
            tr!("Occurred once")
        } else {
            tr!("Occurred %1 times", incident.occurrence_count)
        };
        Self {
            kind: incident.kind,
            title: diagnostic_title(incident.kind),
            recommendation: diagnostic_recommendation(incident.kind),
            metadata: tr!(
                "%1 · %2 · First: %3 · Latest: %4",
                state_label,
                occurrence_label,
                format_system_time(incident.first_seen),
                format_system_time(incident.last_seen)
            ),
            detail: incident
                .technical_detail_expanded
                .then(|| incident.technical_detail.clone()),
        }
    }

    pub(super) fn view(&self) -> Element<SettingsApp> {
        let kind = self.kind;
        let toggle = button(match self.detail {
            Some(_) => tr!("Hide technical details"),
            None => tr!("Show technical details"),
        })
        .plain()
        .on_press(move |app: &mut SettingsApp| {
            app.send(Message::SearchServiceIncidentDetailsToggled(kind));
        });
        let mut parts: Vec<Element<SettingsApp>> = vec![
            text(self.title.clone()).into(),
            paragraph(self.recommendation.clone())
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .width(tondo_ui::fill())
                .into(),
            text(self.metadata.clone())
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
        ];
        let mut actions: Vec<Element<SettingsApp>> = vec![toggle.into()];
        if let Some(detail) = &self.detail {
            parts.push(
                container(
                    paragraph(detail.clone())
                        .size(TextSize::Caption)
                        .width(tondo_ui::fill()),
                )
                .padding(Edges::all(10.0))
                .background(Tone::High)
                .corner(Corner::Row)
                .width(tondo_ui::fill())
                .into(),
            );
            actions.push(
                button(tr!("Copy technical details"))
                    .plain()
                    .on_press(move |app: &mut SettingsApp| {
                        app.send(Message::SearchServiceIncidentDetailsCopyRequested(kind));
                    })
                    .into(),
            );
        }
        parts.push(row(actions).gap(8.0).into());
        column(parts)
            .gap(4.0)
            .padding(Edges {
                top: 8.0,
                bottom: 8.0,
                ..Edges::ZERO
            })
            .width(tondo_ui::fill())
            .into()
    }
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
fn recovery_note(state: &SearchServiceRecoveryState) -> Option<Note> {
    match state {
        SearchServiceRecoveryState::Idle | SearchServiceRecoveryState::Running(_) => None,
        SearchServiceRecoveryState::ConfirmingForceRestart => Some(Note::Hint(tr!(
            "Current indexing work will stop. Index data and settings will be kept."
        ))),
        SearchServiceRecoveryState::Succeeded(SearchServiceRecoveryAction::Restart) => {
            Some(Note::Hint(tr!("Index service restarted successfully.")))
        }
        SearchServiceRecoveryState::Succeeded(SearchServiceRecoveryAction::ForceRestart) => Some(
            Note::Hint(tr!("Index service force restarted successfully.")),
        ),
        SearchServiceRecoveryState::Failed { .. } => Some(Note::Error(tr!(
            "Restart failed. The issue history has the technical details."
        ))),
    }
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
#[path = "index_status_tests.rs"]
mod tests;
