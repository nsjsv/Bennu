use crate::app::actions::ActionRuns;
use iced::widget::{button, column, container, mouse_area, row, scrollable, svg, Column, Svg};
use iced::{Alignment, Element, Length};

use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::app::transfer::{TransferTask, TransferTasks};
use crate::appearance::{
    context_menu_style, enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction,
    error_notification_style, operation_queue_indicator_button_style, path_suggestion_item_style,
};
use crate::formatting::format_middle_ellipsized_text;
use crate::model::{Message, ScrollbarRegion};
use crate::operation_queue_display::{task_detail_text, task_summary};
use crate::view::transfer_task_row::transfer_task_row;
use bennu_preview::operation_progress::{
    active_indeterminate_track_handle, static_indeterminate_track_handle,
};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{
    icon_button_style, normal_button, progress_bar, tooltip, tooltip_bubble,
};
use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::typography::{BOLD, CAPTION_SIZE, TITLE_SIZE};
use bennu_theme::{hex_color, UiColorRoles};
use file_operations::{FileOperationQueue, FileOperationStatus, FileOperationTask, Landing};

pub(crate) const OPERATION_QUEUE_PANEL_WIDTH: f32 = 360.0;
pub(crate) const OPERATION_QUEUE_PANEL_BOTTOM: f32 = 18.0;
pub(crate) const OPERATION_QUEUE_INDICATOR_SIZE: f32 = 30.0;
pub(crate) const OPERATION_QUEUE_INDICATOR_RIGHT: f32 = 14.0;
pub(crate) const OPERATION_QUEUE_INDICATOR_BOTTOM: f32 = 14.0;

const TASK_ERROR_MAX_CHARS: usize = 120;
const TASK_ICON_SIZE: f32 = 13.0;
const TASK_BUTTON_SIZE: f32 = 24.0;
const TASK_LIST_MAX_HEIGHT: f32 = 320.0;

/// 圆钮藏不藏、开着的列表收不收都看它，两边不会一个在一个不在。
pub(crate) fn task_list_is_empty(queue: &FileOperationQueue, transfers: &TransferTasks) -> bool {
    queue.task_count() == 0 && transfers.panel_tasks().next().is_none()
}

/// 列表里一个任务都没有时不显示：空着的圆钮一直压在侧栏角上，点开也只有「没有任务」。
/// `colors` 是当前主题的配色：圆钮的底、进度、暂停、出错都跟主题走。
#[allow(clippy::disallowed_methods, reason = "自己生成的任务进度 SVG")]
pub(crate) fn operation_queue_indicator<'a>(
    queue: &'a FileOperationQueue,
    transfers: &TransferTasks,
    animation_frame: u8,
    colors: &UiColorRoles,
) -> Option<Element<'a, Message>> {
    if task_list_is_empty(queue, transfers) {
        return None;
    }
    let svg = Svg::new(svg::Handle::from_memory(
        indicator_svg(
            queue_indicator_ring(queue, transfers, animation_frame),
            queue_indicator_badge(queue, transfers),
            &IndicatorPalette::from(colors),
        )
        .into_bytes(),
    ))
    .width(Length::Fixed(OPERATION_QUEUE_INDICATOR_SIZE))
    .height(Length::Fixed(OPERATION_QUEUE_INDICATOR_SIZE));

    Some(
        button(svg)
            .on_press(Message::FileOperationIndicatorPressed)
            .padding(0)
            .style(operation_queue_indicator_button_style())
            .into(),
    )
}

/// 面板里的一行：文件任务，或 LocalSend 收发（两边各记各的，按开始时间混排）。
pub(crate) enum PanelRow<'a> {
    File(&'a FileOperationTask),
    Transfer(&'a TransferTask),
}

impl PanelRow<'_> {
    fn started_at(&self) -> std::time::SystemTime {
        match self {
            Self::File(task) => task.enqueued_at,
            Self::Transfer(task) => task.started_at,
        }
    }
}

/// `action_runs` 给动作里的任务换上"动作名 · 步骤 (2/3)"的标题。
pub(crate) fn operation_queue_panel<'a>(
    queue: &'a FileOperationQueue,
    transfers: &'a TransferTasks,
    action_runs: &'a ActionRuns,
    animation_frame: u8,
) -> Element<'a, Message> {
    let mut header = row![readable_text(tr!("Tasks"))
        .size(TITLE_SIZE)
        .font(BOLD)
        .width(Length::Fill)]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(clear) = clear_finished_button(queue, transfers) {
        header = header.push(clear);
    }
    let header = header.push(readable_text(match panel_rows(queue, transfers).len() {
        1 => tr!("1 task"),
        count => tr!("%1 tasks", count),
    }));
    let tasks = operation_task_list(queue, transfers, action_runs, animation_frame);

    let scroll_region = ScrollbarRegion::OperationQueue;
    let smooth = smooth_scroll(&scroll_region);
    let scroller = scrollable(smooth.capture(tasks))
        .id(smooth_scroll_id(&scroll_region))
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style);
    let scroller = container(scroller)
        .width(Length::Fill)
        .max_height(TASK_LIST_MAX_HEIGHT);
    let scroller = smooth.drive(enhanced_scrollbar(scroller, ScrollbarAxis::Vertical));
    let content = column![header, scroller].spacing(10);

    container(content)
        .padding(12)
        .width(Length::Fixed(OPERATION_QUEUE_PANEL_WIDTH))
        .style(context_menu_style)
        .into()
}

/// 有做完的任务时「清除已完成」；右下角弹出的列表和停靠区的任务面板共用。
pub(crate) fn clear_finished_button(
    queue: &FileOperationQueue,
    transfers: &TransferTasks,
) -> Option<Element<'static, Message>> {
    (queue.has_terminal_tasks() || transfers.has_terminal()).then(|| {
        task_control_button(
            tr!("Clear Finished"),
            Message::FileOperationClearFinishedRequested,
        )
    })
}

/// 任务一行一个，最新的在上面；右下角弹出的列表和停靠区的任务面板共用。
pub(crate) fn operation_task_list<'a>(
    queue: &'a FileOperationQueue,
    transfers: &'a TransferTasks,
    action_runs: &'a ActionRuns,
    animation_frame: u8,
) -> Column<'a, Message> {
    let rows = panel_rows(queue, transfers);
    let mut tasks = column![].spacing(6);
    if rows.is_empty() {
        return tasks.push(empty_queue_row());
    }
    for row in rows {
        tasks = tasks.push(match row {
            PanelRow::File(task) => {
                operation_task_row(task, action_runs.label_for(task.id), animation_frame)
            }
            PanelRow::Transfer(task) => transfer_task_row(transfers, task, animation_frame),
        });
    }
    tasks
}

fn operation_queue_display_tasks(
    queue: &FileOperationQueue,
) -> impl Iterator<Item = &FileOperationTask> {
    queue.tasks().iter().rev()
}

/// 最新的在上面；同一时刻开始的保持各自原来的先后。
pub(crate) fn panel_rows<'a>(
    queue: &'a FileOperationQueue,
    transfers: &'a TransferTasks,
) -> Vec<PanelRow<'a>> {
    let mut rows: Vec<PanelRow<'a>> = operation_queue_display_tasks(queue)
        .map(PanelRow::File)
        .chain(transfers.panel_tasks().rev().map(PanelRow::Transfer))
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.started_at()));
    rows
}

/// 一行一个任务：一句话说清做什么、右边是小图标按钮；在做时一条进度条，下面一行进度或状态；
/// 有提示、出错再各一行。右键是这一行的菜单（复制详情）。
fn operation_task_row<'a>(
    task: &'a FileOperationTask,
    action_label: Option<&str>,
    animation_frame: u8,
) -> Element<'a, Message> {
    let header = row![
        readable_text(task_summary(&task.operation, action_label)).width(Length::Fill),
        task_controls_row(file_task_controls(task)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let mut body = column![header].spacing(4).width(Length::Fill);
    if !task.status.is_terminal() {
        body = body.push(task_progress_bar(task, animation_frame));
    }
    body = body.push(
        readable_text(task_detail_text(task))
            .size(CAPTION_SIZE)
            .width(Length::Fill),
    );
    if let Some(warning) = task.completion_warning.as_deref() {
        body = body.push(
            readable_text(warning.to_owned())
                .size(CAPTION_SIZE)
                .width(Length::Fill),
        );
    }
    if let Some(error) = task.error.as_deref() {
        body = body.push(
            readable_text(format_middle_ellipsized_text(error, TASK_ERROR_MAX_CHARS))
                .size(CAPTION_SIZE)
                .width(Length::Fill),
        );
    }

    let item = container(body).padding([6, 8]).width(Length::Fill);
    let item = if task.status == FileOperationStatus::Failed {
        item.style(error_notification_style)
    } else {
        item.style(path_suggestion_item_style)
    };
    let row = mouse_area(item).on_right_press(Message::FileOperationMenuRequested(task.id));
    // 做完了、结果看得到的行：点一下去结果所在的地方。
    if task.status == FileOperationStatus::Completed && task.landing != Landing::Nowhere {
        row.on_press(Message::FileOperationLandingOpened(task.id))
            .interaction(iced::mouse::Interaction::Pointer)
            .into()
    } else {
        row.into()
    }
}

fn task_progress_bar(task: &FileOperationTask, animation_frame: u8) -> Element<'static, Message> {
    match task.progress.fraction() {
        Some(fraction) => progress_bar(0.0..=1.0, fraction)
            .girth(Length::Fixed(3.0))
            .into(),
        None if matches!(
            task.status,
            FileOperationStatus::Running | FileOperationStatus::Canceling
        ) =>
        {
            Svg::new(active_indeterminate_track_handle(animation_frame))
                .width(Length::Fill)
                .height(Length::Fixed(4.0))
                .into()
        }
        None => Svg::new(static_indeterminate_track_handle())
            .width(Length::Fill)
            .height(Length::Fixed(4.0))
            .into(),
    }
}

fn empty_queue_row() -> Element<'static, Message> {
    container(readable_text(tr!("No tasks")).width(Length::Fill))
        .padding(10)
        .width(Length::Fill)
        .style(path_suggestion_item_style)
        .into()
}

/// 任务一行右边的一个小图标按钮：图标、悬停说的、按了发的。
pub(crate) struct TaskControl {
    pub(crate) icon: IconSymbol,
    pub(crate) label: String,
    pub(crate) message: Message,
}

/// 暂停 / 继续、取消（在做时），重试（失败了、能只做剩下的），清除（结束后）。
pub(crate) fn file_task_controls(task: &FileOperationTask) -> Vec<TaskControl> {
    let active = matches!(
        task.status,
        FileOperationStatus::Running | FileOperationStatus::Paused
    );
    let mut controls = Vec::new();
    if active && task.operation.supports_pause() {
        let (icon, label) = match task.status {
            FileOperationStatus::Paused => (IconSymbol::Play, tr!("Resume")),
            _ => (IconSymbol::Pause, tr!("Pause")),
        };
        controls.push(TaskControl {
            icon,
            label,
            message: Message::FileOperationPauseToggled(task.id),
        });
    }
    if active {
        controls.push(TaskControl {
            icon: IconSymbol::Close,
            label: tr!("Cancel"),
            message: Message::FileOperationCancelRequested(task.id),
        });
    }
    if task.retry.is_some() {
        controls.push(TaskControl {
            icon: IconSymbol::RotateCcw,
            label: tr!("Retry"),
            message: Message::FileOperationRetryRequested(task.id),
        });
    }
    if task.status.is_terminal() {
        controls.push(TaskControl {
            icon: IconSymbol::Close,
            label: tr!("Clear"),
            message: Message::FileOperationClearRequested(task.id),
        });
    }
    controls
}

/// 小图标，悬停说是什么。
pub(crate) fn task_controls_row(controls: Vec<TaskControl>) -> Element<'static, Message> {
    let mut row = row![].spacing(2).align_y(Alignment::Center);
    for control in controls {
        row = row.push(task_icon_button(
            control.icon,
            control.label,
            control.message,
        ));
    }
    row.into()
}

fn task_icon_button(
    icon: IconSymbol,
    label: String,
    message: Message,
) -> Element<'static, Message> {
    tooltip(
        button(themed_icon(icon, IconTone::Normal, TASK_ICON_SIZE))
            .padding(4)
            .width(Length::Fixed(TASK_BUTTON_SIZE))
            .height(Length::Fixed(TASK_BUTTON_SIZE))
            .style(icon_button_style)
            .on_press(message),
        tooltip_bubble(label),
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

fn task_control_button(label: String, message: Message) -> Element<'static, Message> {
    normal_button(readable_text(label)).on_press(message).into()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum QueueIndicatorRing {
    Hidden,
    Determinate {
        fraction: f32,
        tone: QueueIndicatorTone,
    },
    ActiveIndeterminate {
        animation_frame: u8,
    },
    PausedIndeterminate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueIndicatorTone {
    Active,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueIndicatorBadge {
    Hidden,
    Count(usize),
    Error,
    Warning,
    Paused,
}

pub(crate) fn queue_indicator_ring(
    queue: &FileOperationQueue,
    transfers: &TransferTasks,
    animation_frame: u8,
) -> QueueIndicatorRing {
    if let Some(fraction) = queue.indicator_progress() {
        return QueueIndicatorRing::Determinate {
            fraction,
            tone: if queue.active_work_is_paused() {
                QueueIndicatorTone::Paused
            } else {
                QueueIndicatorTone::Active
            },
        };
    }
    if queue.active_work_is_paused() {
        return QueueIndicatorRing::PausedIndeterminate;
    }
    // 文件任务没有确定进度时，进度环跟着 LocalSend 收发走。
    if !queue.has_active_task() {
        if let Some(fraction) = transfers.active_fraction() {
            return QueueIndicatorRing::Determinate {
                fraction,
                tone: QueueIndicatorTone::Active,
            };
        }
    }
    if queue.has_active_task() || transfers.has_active() {
        QueueIndicatorRing::ActiveIndeterminate { animation_frame }
    } else {
        QueueIndicatorRing::Hidden
    }
}

pub(crate) fn queue_indicator_badge(
    queue: &FileOperationQueue,
    transfers: &TransferTasks,
) -> QueueIndicatorBadge {
    let unread = queue.unread_count() + transfers.unread_count();
    if unread > 1 {
        QueueIndicatorBadge::Count(unread.min(99))
    } else if queue.has_unread_failed_task() || transfers.has_unread_failed() {
        QueueIndicatorBadge::Error
    } else if queue.has_unread_warning_task() {
        QueueIndicatorBadge::Warning
    } else if queue.active_work_is_paused() {
        QueueIndicatorBadge::Paused
    } else {
        QueueIndicatorBadge::Hidden
    }
}

/// 圆钮各部分的颜色（`#rrggbb`）。
struct IndicatorPalette {
    disc: String,
    glyph: String,
    track: String,
    active: String,
    on_active: String,
    paused: String,
    on_paused: String,
    error: String,
    on_error: String,
}

impl From<&UiColorRoles> for IndicatorPalette {
    fn from(colors: &UiColorRoles) -> Self {
        Self {
            disc: hex_color(colors.surface_container_highest),
            glyph: hex_color(colors.on_surface),
            track: hex_color(colors.outline_variant),
            active: hex_color(colors.primary),
            on_active: hex_color(colors.on_primary),
            paused: hex_color(colors.tertiary),
            on_paused: hex_color(colors.on_tertiary),
            error: hex_color(colors.error),
            on_error: hex_color(colors.on_error),
        }
    }
}

fn indicator_svg(
    ring: QueueIndicatorRing,
    badge: QueueIndicatorBadge,
    palette: &IndicatorPalette,
) -> String {
    let circumference = 2.0 * std::f32::consts::PI * 12.0;
    let progress_svg = match ring {
        QueueIndicatorRing::Hidden => String::new(),
        QueueIndicatorRing::Determinate { fraction, tone } => {
            let offset = circumference * (1.0 - fraction.clamp(0.0, 1.0));
            let stroke = match tone {
                QueueIndicatorTone::Active => &palette.active,
                QueueIndicatorTone::Paused => &palette.paused,
            };
            format!(
                r#"<circle data-progress-kind="determinate" cx="15" cy="15" r="12" fill="none" stroke="{stroke}" stroke-width="2.6" stroke-linecap="round" stroke-dasharray="{circumference:.2}" stroke-dashoffset="{offset:.2}" transform="rotate(-90 15 15)"/>"#
            )
        }
        QueueIndicatorRing::ActiveIndeterminate { animation_frame } => {
            let dash_offset = animation_frame % 12;
            let stroke = &palette.active;
            format!(
                r##"<circle data-progress-kind="indeterminate" cx="15" cy="15" r="12" fill="none" stroke="{stroke}" stroke-width="2.6" stroke-linecap="round" stroke-dasharray="7 5" stroke-dashoffset="-{dash_offset}" transform="rotate(-90 15 15)"/>"##
            )
        }
        QueueIndicatorRing::PausedIndeterminate => {
            let stroke = &palette.paused;
            format!(
                r##"<circle data-progress-kind="indeterminate" cx="15" cy="15" r="12" fill="none" stroke="{stroke}" stroke-width="2.6" stroke-linecap="round" stroke-dasharray="7 5" transform="rotate(-90 15 15)"/>"##
            )
        }
    };

    let badge = match badge {
        QueueIndicatorBadge::Hidden => None,
        QueueIndicatorBadge::Count(count) => {
            Some((count.to_string(), &palette.active, &palette.on_active))
        }
        QueueIndicatorBadge::Error => Some(("!".to_owned(), &palette.error, &palette.on_error)),
        QueueIndicatorBadge::Warning => Some(("!".to_owned(), &palette.paused, &palette.on_paused)),
        QueueIndicatorBadge::Paused => Some(("||".to_owned(), &palette.paused, &palette.on_paused)),
    };
    let badge_svg = badge
        .map(|(label, fill, text)| {
            format!(
                r##"<circle cx="23" cy="7" r="5.2" fill="{fill}"/>
<text x="23" y="9.8" text-anchor="middle" font-family="sans-serif" font-size="7.4" font-weight="700" fill="{text}">{label}</text>"##
            )
        })
        .unwrap_or_default();

    let IndicatorPalette {
        disc, glyph, track, ..
    } = palette;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="30" viewBox="0 0 30 30">
<circle cx="15" cy="15" r="14" fill="{disc}" fill-opacity="0.94"/>
<circle cx="15" cy="15" r="12" fill="none" stroke="{track}" stroke-opacity="0.6" stroke-width="2.6"/>
{progress_svg}
<g transform="translate(6.4 6.4) scale(0.72)" fill="none" stroke="{glyph}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
<rect x="3" y="5" width="6" height="6" rx="1"/>
<path d="m3 17 2 2 4-4"/>
<path d="M13 6h8"/>
<path d="M13 12h8"/>
<path d="M13 18h8"/>
</g>
{badge_svg}
</svg>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> IndicatorPalette {
        IndicatorPalette::from(&bennu_theme::ui_colors(&iced::Theme::Dark))
    }

    /// 圆钮的进度、出错颜色来自主题，不是写死的蓝、红。
    #[test]
    fn indicator_colors_follow_the_theme() {
        let colors = bennu_theme::ui_colors(&iced::Theme::Light);
        let svg = indicator_svg(
            QueueIndicatorRing::Determinate {
                fraction: 0.5,
                tone: QueueIndicatorTone::Active,
            },
            QueueIndicatorBadge::Error,
            &IndicatorPalette::from(&colors),
        );

        assert!(svg.contains(&format!(r#"stroke="{}""#, hex_color(colors.primary))));
        assert!(svg.contains(&format!(r#"fill="{}""#, hex_color(colors.error))));
        assert!(!svg.contains("#3b82f6"));
    }

    #[test]
    fn the_indicator_shows_only_while_the_list_has_tasks() {
        let mut queue = FileOperationQueue::new();
        let transfers = TransferTasks::default();
        let colors = bennu_theme::ui_colors(&iced::Theme::Dark);
        assert!(operation_queue_indicator(&queue, &transfers, 0, &colors).is_none());

        let task_id = queue.enqueue(file_operations::QueuedFileOperation::CreateDirectory {
            parent: std::path::PathBuf::from("/first"),
        });
        assert!(operation_queue_indicator(&queue, &transfers, 0, &colors).is_some());

        // 做完了还在列表里（没清掉）：照样显示，点开能看结果、重试。
        queue.finish(
            task_id,
            file_operations::FileOperationFinish::Succeeded(
                file_operations::FileOperationOutcome::NoHistory,
            ),
        );
        assert!(operation_queue_indicator(&queue, &transfers, 0, &colors).is_some());
        queue.clear_terminal_tasks();
        assert!(operation_queue_indicator(&queue, &transfers, 0, &colors).is_none());
    }

    #[test]
    fn indicator_hides_progress_ring_for_completed_only_tasks() {
        let svg = indicator_svg(
            QueueIndicatorRing::Hidden,
            QueueIndicatorBadge::Count(1),
            &palette(),
        );

        assert!(!svg.contains("data-progress-kind"));
    }

    #[test]
    fn indicator_hides_badge_after_tasks_are_read() {
        let svg = indicator_svg(
            QueueIndicatorRing::Hidden,
            QueueIndicatorBadge::Hidden,
            &palette(),
        );

        assert!(!svg.contains("<text"));
    }

    #[test]
    fn active_indeterminate_indicator_has_no_completion_fraction() {
        let svg = indicator_svg(
            QueueIndicatorRing::ActiveIndeterminate { animation_frame: 0 },
            QueueIndicatorBadge::Hidden,
            &palette(),
        );

        assert!(svg.contains(r#"data-progress-kind="indeterminate""#));
        assert!(svg.contains(r#"stroke-dasharray="7 5""#));
        assert!(!svg.contains("0.35"));
    }

    #[test]
    fn task_panel_displays_newest_first() {
        let mut queue = FileOperationQueue::new();
        let first_id = queue.enqueue(file_operations::QueuedFileOperation::CreateDirectory {
            parent: std::path::PathBuf::from("/first"),
        });
        let second_id = queue.enqueue(file_operations::QueuedFileOperation::CreateDirectory {
            parent: std::path::PathBuf::from("/second"),
        });

        let displayed_ids = operation_queue_display_tasks(&queue)
            .map(|task| task.id)
            .collect::<Vec<_>>();

        assert_eq!(displayed_ids, vec![second_id, first_id]);
    }

    #[test]
    fn localsend_rows_mix_with_file_tasks_newest_first() {
        let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
        let older = crate::app::transfer::tests::start_sending(&mut browser, "phone");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let file = browser.operation_queue.enqueue(
            file_operations::QueuedFileOperation::CreateDirectory {
                parent: std::path::PathBuf::from("/first"),
            },
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        let newer = crate::app::transfer::tests::start_sending(&mut browser, "tablet");

        let order: Vec<String> = panel_rows(&browser.operation_queue, &browser.transfer_tasks)
            .into_iter()
            .map(|row| match row {
                PanelRow::File(task) => format!("file {}", task.id),
                PanelRow::Transfer(task) => format!("transfer {}", task.id),
            })
            .collect();

        assert_eq!(
            order,
            [
                format!("transfer {newer}"),
                format!("file {file}"),
                format!("transfer {older}")
            ]
        );
        // 未读角标把两边加起来。
        assert_eq!(
            queue_indicator_badge(&browser.operation_queue, &browser.transfer_tasks),
            QueueIndicatorBadge::Count(3)
        );
    }

    #[test]
    fn indeterminate_indicator_animation_changes_only_dash_phase() {
        let first = indicator_svg(
            QueueIndicatorRing::ActiveIndeterminate { animation_frame: 0 },
            QueueIndicatorBadge::Hidden,
            &palette(),
        );
        let second = indicator_svg(
            QueueIndicatorRing::ActiveIndeterminate { animation_frame: 1 },
            QueueIndicatorBadge::Hidden,
            &palette(),
        );

        assert!(first.contains(r#"stroke-dasharray="7 5""#));
        assert!(second.contains(r#"stroke-dasharray="7 5""#));
        assert_ne!(first, second);
    }
}
