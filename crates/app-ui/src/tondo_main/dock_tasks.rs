//! 停靠栏里的任务面板：上面是正在做和刚做完的任务（文件任务、LocalSend 收发按开始时间混排，最新的在上），下面是
//! 能撤销的操作，最新的在上；撤销只能按顺序，点第 n 条等于连按 n 次 Ctrl+Z。每个任务一张卡片：一句话说做什么、
//! 右边小图标按钮（暂停、取消、重试、清除），在做时一条进度（不知道多少的转个小圈），下面一行进度或状态，有提醒、
//! 出错再各一行。做完了、结果看得到的点一下去结果在的地方；右键复制详情。字和按钮都和 iced 版是同一份。

use file_operations::{FileOperationStatus, FileOperationTask, Landing};
use tondo_ui::{
    button, column, container, context_menu, fill, icon_button, item, menu_item, paragraph,
    progress, progress_ring, row, scroll, space, text, tooltip, Align, Corner, Edges, Element,
    TextSize, Tone,
};

use super::dock::dock_menu;
use super::MainShell;
use crate::app::right_preview_panel::PANEL_CONTENT_PADDING;
use crate::app::transfer::TransferTask;
use crate::formatting::format_middle_ellipsized_text;
use crate::model::Message;
use crate::operation_queue_display::{task_detail_text, task_summary};
use crate::operation_queue_view::{file_task_controls, panel_rows, PanelRow, TaskControl};
use crate::view::transfer_task_row::{transfer_controls, transfer_lines, TransferLines};

const TASK_ERROR_MAX_CHARS: usize = 120;
/// 卡片里留多少、卡片之间隔多远、不知道进度时转的小圈多大（逻辑像素）。
const CARD_PADDING: Edges = Edges::symmetric(8.0, 10.0);
const CARD_GAP: f32 = 6.0;
const SECTION_GAP: f32 = 14.0;
const SPINNER: f32 = 12.0;

pub(super) fn tasks(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let mut tasks_header = vec![heading(tr!("Tasks"))];
    let queue = &browser.operation_queue;
    if queue.has_terminal_tasks() || browser.transfer_tasks.has_terminal() {
        tasks_header.push(
            button(tr!("Clear Finished"))
                .plain()
                .on_press(|shell: &mut MainShell| {
                    shell.dispatch(Message::FileOperationClearFinishedRequested);
                })
                .into(),
        );
    }
    let content = column![
        tondo_ui::row(tasks_header)
            .align(Align::Center)
            .width(fill()),
        task_list(shell),
        heading(tr!("History")),
        history(shell),
    ]
    .gap(SECTION_GAP)
    .width(fill());
    let content = container(content)
        .padding(PANEL_CONTENT_PADDING)
        .width(fill());
    context_menu(scroll(content), dock_menu).into()
}

fn heading(label: String) -> Element<MainShell> {
    container(text(label).weight(tondo::FontWeight::Semibold))
        .width(fill())
        .into()
}

/// 任务一张卡片一个，最新的在上面；一个都没有时说一声。弹出的任务列表也用它。
pub(super) fn task_list(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let rows = panel_rows(&browser.operation_queue, &browser.transfer_tasks);
    if rows.is_empty() {
        return text(tr!("No tasks")).tone(Tone::Muted).into();
    }
    let cards = rows
        .into_iter()
        .map(|row| match row {
            PanelRow::File(task) => file_task(shell, task),
            PanelRow::Transfer(task) => transfer_task(shell, task),
        })
        .collect();
    tondo_ui::column(cards).gap(CARD_GAP).width(fill()).into()
}

fn file_task(shell: &MainShell, task: &FileOperationTask) -> Element<MainShell> {
    let summary = task_summary(
        &task.operation,
        shell.browser.action_runs.label_for(task.id),
    );
    let running = matches!(
        task.status,
        FileOperationStatus::Running | FileOperationStatus::Canceling
    );
    let fraction = (!task.status.is_terminal())
        .then(|| task.progress.fraction())
        .flatten()
        .map(f64::from);
    let mut notes = Vec::new();
    if let Some(warning) = task.completion_warning.as_deref() {
        notes.push((warning.to_owned(), Tone::Muted));
    }
    if let Some(error) = task.error.as_deref() {
        notes.push((
            format_middle_ellipsized_text(error, TASK_ERROR_MAX_CHARS),
            Tone::Danger,
        ));
    }
    let card = card(
        shell,
        Card {
            title: summary,
            controls: file_task_controls(task),
            fraction,
            spinning: running && fraction.is_none(),
            detail: task_detail_text(task),
            notes,
            failed: task.status == FileOperationStatus::Failed,
        },
    );
    let task_id = task.id;
    // 做完了、结果看得到的：点一下去结果所在的地方。
    let card =
        match task.status == FileOperationStatus::Completed && task.landing != Landing::Nowhere {
            true => item(card)
                .on_press(move |shell: &mut MainShell| {
                    shell.dispatch(Message::FileOperationLandingOpened(task_id));
                })
                .into(),
            false => card,
        };
    context_menu(card, move |_: &MainShell| {
        vec![
            menu_item(tr!("Copy Details")).on_press(move |shell: &mut MainShell| {
                shell.dispatch(Message::FileOperationDetailsCopyRequested(task_id));
            }),
        ]
    })
    .into()
}

fn transfer_task(shell: &MainShell, task: &TransferTask) -> Element<MainShell> {
    let fraction = shell.browser.transfer_tasks.fraction(task);
    let TransferLines {
        title,
        detail,
        failures,
    } = transfer_lines(task, fraction);
    let done = task.is_terminal();
    card(
        shell,
        Card {
            title,
            controls: transfer_controls(task),
            fraction: fraction.filter(|_| !done).map(f64::from),
            spinning: !done && fraction.is_none(),
            detail,
            notes: failures
                .into_iter()
                .map(|failure| (failure, Tone::Muted))
                .collect(),
            failed: task.is_failed(),
        },
    )
}

/// 一张卡片上的东西。
struct Card {
    title: String,
    controls: Vec<TaskControl>,
    /// 在做、知道做了多少时的进度。
    fraction: Option<f64>,
    /// 在做、不知道做了多少：状态那一行前面转个小圈。
    spinning: bool,
    detail: String,
    /// 提醒、出错、没成的文件，各一行，和它们的颜色。
    notes: Vec<(String, Tone)>,
    failed: bool,
}

fn card(shell: &MainShell, card: Card) -> Element<MainShell> {
    let mut header: Vec<Element<MainShell>> =
        vec![container(text(card.title)).width(fill()).into()];
    header.extend(card.controls.into_iter().map(|control| {
        let message = control.message;
        tooltip(
            icon_button(shell.pictures.symbol(control.icon))
                .on_press(move |shell: &mut MainShell| shell.dispatch(message.clone())),
            control.label,
        )
        .into()
    }));
    let mut lines = vec![tondo_ui::row(header)
        .gap(2.0)
        .align(Align::Center)
        .width(fill())
        .into()];
    if let Some(fraction) = card.fraction {
        lines.push(progress(fraction).into());
    }
    let detail = text(card.detail).size(TextSize::Caption).tone(Tone::Muted);
    lines.push(match card.spinning {
        true => row![progress_ring(None).size(SPINNER), detail]
            .gap(6.0)
            .align(Align::Center)
            .into(),
        false => detail.into(),
    });
    // 出错的原因、没成的文件可能很长：折行，能选着复制。
    lines.extend(card.notes.into_iter().map(|(note, tone)| {
        paragraph(note)
            .size(TextSize::Caption)
            .tone(tone)
            .width(fill())
            .into()
    }));
    let background = match card.failed {
        true => Tone::DangerSoft,
        false => Tone::Raised,
    };
    container(tondo_ui::column(lines).gap(4.0).width(fill()))
        .padding(CARD_PADDING)
        .background(background)
        .corner(Corner::Control)
        .width(fill())
        .into()
}

/// 能撤销的操作，最新的在上；点第 n 条撤到那里。
fn history(shell: &MainShell) -> Element<MainShell> {
    let summaries = shell.browser.undo_summaries();
    if summaries.is_empty() {
        return text(tr!("Nothing to undo")).tone(Tone::Muted).into();
    }
    let rows = summaries
        .into_iter()
        .enumerate()
        .map(|(index, summary)| {
            let label = match index {
                0 => tr!("Undo"),
                _ => tr!("Undo to Here"),
            };
            row![
                container(text(summary)).width(fill()),
                space(8, 0),
                button(label).on_press(move |shell: &mut MainShell| {
                    shell.dispatch(Message::UndoFileOperations(index + 1));
                }),
            ]
            .align(Align::Center)
            .width(fill())
            .into()
        })
        .collect();
    tondo_ui::column(rows).gap(6.0).width(fill()).into()
}
