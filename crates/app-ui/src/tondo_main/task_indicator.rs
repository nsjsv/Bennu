//! 任务圆钮和弹出的任务列表：有任务（文件任务、LocalSend 收发）时侧栏右下角一个圆钮，外面一圈是进度（不知道多少
//! 时转圈），角上的小圆点说有几个没看过的、出错了、有提醒、暂停着；点它在上面弹出任务列表，和停靠栏的任务面板是
//! 同一套卡片。侧栏藏起来时圆钮在文件区左下角。停靠栏显示着任务面板时进度在那里看得到，不画圆钮。

use tondo_ui::{
    button, column, container, fill, icon_button, layers, popover, progress_ring, scroll, text,
    tooltip, Align, Corner, Edges, Element, Length, TextSize, Tone,
};

use bennu_theme::icons::IconSymbol;

use super::{dock_tasks, MainShell};
use crate::model::Message;
use crate::operation_queue_view::{
    panel_rows, queue_indicator_badge, queue_indicator_ring, task_list_is_empty,
    QueueIndicatorBadge, QueueIndicatorRing,
};
use crate::right_dock::DockPanel;

/// 圆钮离边多远、外面那圈多大（逻辑像素）。
pub(super) const INDICATOR_MARGIN: f32 = 14.0;
const RING: f32 = 34.0;
/// 弹出的列表多宽、最多多高（逻辑像素）。
const LIST_WIDTH: f32 = 360.0;
const LIST_MAX_HEIGHT: f32 = 320.0;

/// 圆钮（连着它弹出的列表）；没有任务、任务面板显示着时没有。
pub(super) fn task_indicator(shell: &MainShell) -> Option<Element<MainShell>> {
    let browser = &shell.browser;
    let (queue, transfers) = (&browser.operation_queue, &browser.transfer_tasks);
    if task_list_is_empty(queue, transfers) || browser.right_dock.layout().shows(DockPanel::TaskLog)
    {
        return None;
    }
    // 圆钮自己转、自己滑，不用状态机那一帧一帧的计数。
    let ring = match queue_indicator_ring(queue, transfers, 0) {
        QueueIndicatorRing::Hidden => None,
        QueueIndicatorRing::Determinate { fraction, .. } => Some(Some(f64::from(fraction))),
        QueueIndicatorRing::ActiveIndeterminate { .. } => Some(None),
        // 暂停着不转：停在一圈的开头，角上的小圆点说暂停了。
        QueueIndicatorRing::PausedIndeterminate => Some(Some(0.0)),
    };
    let open = queue.is_panel_open();
    let press = icon_button(shell.pictures.symbol(IconSymbol::ListChecks))
        .toggled(open)
        .on_press(|shell: &mut MainShell| shell.dispatch(Message::FileOperationIndicatorPressed));
    let mut parts: Vec<Element<MainShell>> = Vec::new();
    if let Some(fraction) = ring {
        parts.push(progress_ring(fraction).size(RING).into());
    }
    parts.push(tooltip(press, tr!("Tasks")).into());
    let mut indicator = vec![layers(parts).align(Align::Center).into()];
    if let Some(badge) = badge(queue_indicator_badge(queue, transfers)) {
        indicator.push(badge);
    }
    // 小圆点压在右上角。
    let indicator = layers(indicator).align(Align::End).align_y(Align::Start);
    Some(
        popover(indicator, open.then(|| task_list(shell)))
            .on_dismiss(|shell: &mut MainShell| shell.dispatch(Message::FileOperationListDismissed))
            .into(),
    )
}

/// 角上的小圆点：几个没看过的（多于一个时）、有出错的（红的，几个没看过照样写）、有提醒、暂停着。
fn badge(badge: QueueIndicatorBadge) -> Option<Element<MainShell>> {
    let (label, background, tone) = match badge {
        QueueIndicatorBadge::Hidden => return None,
        QueueIndicatorBadge::Count(count) => (count.to_string(), Tone::Accent, Tone::OnAccent),
        QueueIndicatorBadge::Error(1) => ("!".to_owned(), Tone::Danger, Tone::OnAccent),
        QueueIndicatorBadge::Error(count) => (count.to_string(), Tone::Danger, Tone::OnAccent),
        QueueIndicatorBadge::Warning => ("!".to_owned(), Tone::AccentSoft, Tone::OnAccentSoft),
        QueueIndicatorBadge::Paused => ("‖".to_owned(), Tone::High, Tone::Text),
    };
    Some(
        container(
            text(label)
                .size(TextSize::Caption)
                .weight(tondo::FontWeight::Bold)
                .tone(tone),
        )
        .padding(Edges::symmetric(0.0, 5.0))
        .background(background)
        .corner(Corner::Round)
        .into(),
    )
}

/// 弹出的任务列表：标题、清除已完成、共几个，下面是任务卡片，多了在里面滚。
fn task_list(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let count = panel_rows(&browser.operation_queue, &browser.transfer_tasks).len();
    let mut header: Vec<Element<MainShell>> = vec![container(
        text(tr!("Tasks"))
            .size(TextSize::Heading)
            .weight(tondo::FontWeight::Semibold),
    )
    .width(fill())
    .into()];
    if browser.operation_queue.has_terminal_tasks() || browser.transfer_tasks.has_terminal() {
        header.push(
            button(tr!("Clear Finished"))
                .plain()
                .on_press(|shell: &mut MainShell| {
                    shell.dispatch(Message::FileOperationClearFinishedRequested);
                })
                .into(),
        );
    }
    header.push(
        text(match count {
            1 => tr!("1 task"),
            count => tr!("%1 tasks", count),
        })
        .tone(Tone::Muted)
        .into(),
    );
    column![
        tondo_ui::row(header)
            .gap(8.0)
            .align(Align::Center)
            .width(fill()),
        container(scroll(dock_tasks::task_list(shell)).height(Length::Hug))
            .max_height(LIST_MAX_HEIGHT),
    ]
    .gap(10.0)
    .width(LIST_WIDTH)
    .into()
}
