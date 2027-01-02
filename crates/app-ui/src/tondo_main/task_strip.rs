//! 左下角说任务的一条：最近一件做的是什么，在做时前面一圈是进度、后面写做到几成，同时好几件时说几件；做完了是勾，没做成的
//! 是红的三角。最后的小圆点说有几个没看过的、出错了、有提醒、暂停着。点它在上面弹出任务列表，和停靠栏的任务面板是同一套卡片。
//! 侧栏开着时在侧栏底下自己占一条，藏起来时在底部条最前面：哪儿都不压着别的。停靠栏显示着任务面板时没有。

use tondo_ui::{
    column, container, fill, icon, item, popover, progress_ring, reveal, row, rule, scroll, space,
    swap, text, Align, Corner, Edges, Element, Length, TextSize, Tone, CONTROL_HEIGHT,
};

use bennu_theme::icons::IconSymbol;
use tondo_ui::nav_sizes::{ICON, ICON_GAP, INSET};

use super::view::RAIL_INSET;
use super::{dock_tasks, MainShell};
use crate::app::toolbar::BOTTOM_ROW_HEIGHT;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::operation_queue_display::task_summary;
use crate::operation_queue_view::{
    panel_rows, queue_indicator_badge, queue_indicator_ring, PanelRow, QueueIndicatorBadge,
    QueueIndicatorRing,
};
use crate::view::transfer_task_row::transfer_lines;

/// 前面那一圈、勾多大（逻辑像素）。
const MARK: f32 = 14.0;
/// 离这一条的上下边多远（逻辑像素）。
const AROUND: f32 = 2.0;
/// 在底部条里最宽多宽（逻辑像素）。
const WIDEST: f32 = 260.0;
/// 弹出的列表多宽、最多多高（逻辑像素）。
const LIST_WIDTH: f32 = 360.0;
const LIST_MAX_HEIGHT: f32 = 320.0;

/// 侧栏底下的那一条，和底部条一样高，两边的线连着。
pub(super) fn under_sidebar(shell: &MainShell) -> Option<Element<MainShell>> {
    let strip = strip(shell, fill())?;
    let strip = container(strip)
        .padding(Edges::symmetric(AROUND, RAIL_INSET))
        .width(fill())
        .height(BOTTOM_ROW_HEIGHT);
    Some(column![rule(), strip].width(fill()).into())
}

/// 底部条最前面的那一段，和侧栏底下那一条站在同一处：侧栏收起、展开时它不挪窝。
pub(super) fn in_bottom_bar(shell: &MainShell) -> Option<Element<MainShell>> {
    let strip = container(strip(shell, Length::Hug)?)
        .max_width(WIDEST)
        .padding(Edges {
            left: RAIL_INSET,
            ..Edges::symmetric(AROUND, 0.0)
        })
        .height(BOTTOM_ROW_HEIGHT);
    Some(strip.into())
}

fn strip(shell: &MainShell, width: Length) -> Option<Element<MainShell>> {
    let browser = &shell.browser;
    if !browser.tasks_in_corner() {
        return None;
    }
    let (queue, transfers) = (&browser.operation_queue, &browser.transfer_tasks);
    let rows = panel_rows(queue, transfers);
    let doing = rows.iter().filter(|row| !row.is_terminal()).count();
    let told = rows.iter().find(|row| doing == 0 || !row.is_terminal());
    let told = told.expect("有任务才有这一条");
    let (ring, done) = match queue_indicator_ring(queue, transfers) {
        QueueIndicatorRing::Hidden => (None, None),
        QueueIndicatorRing::Determinate { fraction, .. } => {
            let percent = format!("{}%", (fraction * 100.0).floor());
            (Some(Some(f64::from(fraction))), Some(percent))
        }
        QueueIndicatorRing::ActiveIndeterminate => (Some(None), None),
        // 暂停着不转：停在一圈的开头，最后的小圆点说暂停了。
        QueueIndicatorRing::PausedIndeterminate => (Some(Some(0.0)), None),
    };
    let mark: Element<MainShell> = match ring {
        Some(fraction) => Element::from(progress_ring(fraction).size(MARK)).key("做着"),
        None => {
            let (symbol, tone) = match told.is_failed() {
                true => (IconSymbol::TriangleAlert, Tone::Danger),
                false => (IconSymbol::Check, Tone::Muted),
            };
            let mark = icon(shell.pictures.symbol(symbol)).size(MARK).tone(tone);
            Element::from(mark).key(("完了", told.is_failed()))
        }
    };
    let said = match doing {
        0 | 1 => title(browser, told),
        several => tr!("%1 tasks running", several),
    };
    let caption = |words: String| text(words).size(TextSize::Caption).tone(Tone::Muted);
    let said = Element::from(caption(said.clone()).width(width).whole_when_cut()).key(said);
    let badge = badge(queue_indicator_badge(queue, transfers));
    let line = row![
        container(swap(mark).crossfading()).width(ICON).center(),
        space(ICON_GAP, 0),
        container(swap(said).crossfading()).width(width),
        reveal(done.map(|percent| caption(percent).into())).gap(ICON_GAP / 2.0),
        reveal(badge).gap(ICON_GAP / 2.0),
    ]
    .align(Align::Center)
    .padding(Edges::symmetric(0.0, INSET))
    .width(width)
    .height(BOTTOM_ROW_HEIGHT - 2.0 * AROUND);
    let line = item(line).on_press(|shell| shell.dispatch(Message::FileOperationIndicatorPressed));
    let list = queue.is_panel_open().then(|| task_list(shell));
    let strip = popover(line, list)
        .on_dismiss(|shell: &mut MainShell| shell.dispatch(Message::FileOperationListDismissed));
    Some(strip.into())
}

fn title(browser: &FileBrowser, row: &PanelRow<'_>) -> String {
    match row {
        PanelRow::File(task) => {
            task_summary(&task.operation, browser.action_runs.label_for(task.id))
        }
        PanelRow::Transfer(task) => {
            transfer_lines(task, browser.transfer_tasks.fraction(task)).title
        }
    }
}

/// 最后的小圆点：几个没看过的（多于一个时）、有出错的（红的，几个没看过照样写）、有提醒、暂停着。
fn badge(badge: QueueIndicatorBadge) -> Option<Element<MainShell>> {
    let (label, background, tone) = match badge {
        QueueIndicatorBadge::Hidden => return None,
        QueueIndicatorBadge::Count(count) => (count.to_string(), Tone::Accent, Tone::OnAccent),
        QueueIndicatorBadge::Error(1) => ("!".to_owned(), Tone::Danger, Tone::Window),
        QueueIndicatorBadge::Error(count) => (count.to_string(), Tone::Danger, Tone::Window),
        QueueIndicatorBadge::Warning => ("!".to_owned(), Tone::Accent, Tone::OnAccent),
        QueueIndicatorBadge::Paused => ("‖".to_owned(), Tone::Popover, Tone::Text),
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

/// 弹出的任务列表：标题、共几个，右边清除已完成，下面是任务卡片，多了在里面滚。
fn task_list(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let count = panel_rows(&browser.operation_queue, &browser.transfer_tasks).len();
    let title = text(tr!("Tasks"))
        .size(TextSize::Heading)
        .weight(tondo::FontWeight::Semibold);
    let header = row![
        title,
        space(8, 0),
        text(count.to_string()).tone(Tone::Muted),
        space(fill(), 0),
        reveal(dock_tasks::clear_finished(browser)),
    ];
    column![
        // 一直和按钮一样高：清掉以后按钮没了，下面的卡片不往上跳。
        header
            .align(Align::Center)
            .height(CONTROL_HEIGHT)
            .width(fill()),
        container(scroll(dock_tasks::task_list(shell)).height(Length::Hug))
            .max_height(LIST_MAX_HEIGHT),
    ]
    .gap(10.0)
    .width(LIST_WIDTH)
    .into()
}

#[cfg(test)]
#[path = "task_strip_tests.rs"]
mod tests;
