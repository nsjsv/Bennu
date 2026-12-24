//! 记录页：传输记录按天分组（新的在前），每天一个小标题。每条：发出 / 收到图标、文件名或文字开头、
//! 「发给 / 来自 设备 · 大小」、时间；没成的才在时间下面写结果。能打开的（有位置的文件、文字）整行能点。

use std::time::SystemTime;

use bennu_theme::icons::IconSymbol;
use chrono::{DateTime, Datelike, Local, NaiveDate};
use tondo_ui::{column, container, icon, item, row, text, Align, Corner, Edges, TextSize, Tone};

use crate::app::transfer::{Direction, HistoryItem, HistoryRecord, HistoryResult, TransferMessage};
use crate::formatting::{format_file_size, format_middle_ellipsized_text};
use crate::model::Message;
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::page::{group, Item};

const NAME_MAX_CHARS: usize = 34;
const TEXT_PREVIEW_CHARS: usize = 34;
const RESULT_MAX_CHARS: usize = 24;
const ICON_CIRCLE: f32 = 36.0;

pub(super) fn history_list(app: &WindowsApp, records: &[HistoryRecord]) -> Vec<Item> {
    if records.is_empty() {
        let nothing = column![
            icon(app.symbol(IconSymbol::History))
                .size(28.0)
                .tone(Tone::Muted),
            text(tr!("Nothing sent or received yet."))
                .size(TextSize::Caption)
                .tone(Tone::Muted),
        ]
        .gap(10.0)
        .padding(Edges::symmetric(48.0, 0.0))
        .align(Align::Center)
        .width(tondo_ui::fill());
        return vec![Item::from(nothing).key("没有")];
    }
    let today = Local::now().date_naive();
    let mut days: Vec<Item> = Vec::new();
    let mut current: Option<(NaiveDate, Vec<Item>)> = None;
    for record in records {
        let at = local_time(record.at);
        let day = at.date_naive();
        if current.as_ref().map(|(current_day, _)| *current_day) != Some(day) {
            if let Some((day, rows)) = current.take() {
                days.push(group(Some(day_label(day, today)), rows));
            }
            current = Some((day, Vec::new()));
        }
        if let Some((_, rows)) = &mut current {
            rows.push(history_row(app, record, at).key(&record.id));
        }
    }
    if let Some((day, rows)) = current {
        days.push(group(Some(day_label(day, today)), rows));
    }
    days
}

fn local_time(at: SystemTime) -> DateTime<Local> {
    at.into()
}

fn history_row(app: &WindowsApp, record: &HistoryRecord, at: DateTime<Local>) -> Item {
    let symbol = match record.direction {
        Direction::Sent => IconSymbol::ArrowUp,
        Direction::Received => IconSymbol::ArrowDown,
    };
    // 设备名、文件名、文字是用户内容，不做本地化。
    let mut subtitle = vec![match record.direction {
        Direction::Sent => tr!("To %1", record.device),
        Direction::Received => tr!("From %1", record.device),
    }];
    let (name, openable) = match &record.item {
        HistoryItem::File {
            name,
            path,
            size,
            more,
        } => {
            if let Some(size) = size {
                subtitle.push(format_file_size(*size));
            }
            let name = format_middle_ellipsized_text(name, NAME_MAX_CHARS);
            let name = match more {
                0 => name,
                more => tr!("%1 and %2 more", name, more),
            };
            (name, path.is_some() && *more == 0)
        }
        HistoryItem::Text(words) => {
            let preview: String = words.chars().take(TEXT_PREVIEW_CHARS).collect();
            let ellipsis = match words.chars().count() > TEXT_PREVIEW_CHARS {
                true => "…",
                false => "",
            };
            (format!("\u{201c}{preview}{ellipsis}\u{201d}"), true)
        }
    };
    let circle = container(icon(app.symbol(symbol)).size(16.0))
        .background(Tone::High)
        .corner(Corner::Round)
        .width(ICON_CIRCLE)
        .height(ICON_CIRCLE)
        .center();
    let mut trailing: Vec<Item> = vec![text(at.format("%H:%M").to_string())
        .size(TextSize::Caption)
        .tone(Tone::Muted)
        .into()];
    trailing.extend(result_text(&record.result));
    let line = row![
        circle,
        column![
            text(name),
            text(subtitle.join(" · "))
                .size(TextSize::Caption)
                .tone(Tone::Muted),
        ]
        .gap(2.0)
        .width(tondo_ui::fill()),
        column(trailing).gap(2.0).align(Align::End),
    ]
    .gap(12.0)
    .align(Align::Center)
    .padding(Edges::symmetric(8.0, crate::tondo_windows::page::ROW_INSET))
    .width(tondo_ui::fill());
    if !openable {
        return line.into();
    }
    let id = record.id.clone();
    item(line)
        .on_press(move |app: &mut WindowsApp| {
            app.send(Message::Transfer(TransferMessage::HistoryRecordOpened(
                id.clone(),
            )));
        })
        .into()
}

/// 只有没成的写结果；正常完成是默认，不在每条上重复「已完成」。
fn result_text(result: &HistoryResult) -> Option<Item> {
    let (label, tone) = match result {
        HistoryResult::Done => return None,
        HistoryResult::Canceled => (tr!("Canceled"), Tone::Muted),
        HistoryResult::Declined => (tr!("Declined"), Tone::Danger),
        HistoryResult::TooManyPinAttempts => (tr!("Too many wrong PINs"), Tone::Danger),
        HistoryResult::Failed(reason) => (
            format_middle_ellipsized_text(&tr!("Failed: %1", reason), RESULT_MAX_CHARS),
            Tone::Danger,
        ),
    };
    Some(text(label).size(TextSize::Caption).tone(tone).into())
}

/// 今天、昨天；今年「11-08」；更早「2025-11-08」（本地时间）。
fn day_label(day: NaiveDate, today: NaiveDate) -> String {
    if day == today {
        tr!("Today")
    } else if today.pred_opt() == Some(day) {
        tr!("Yesterday")
    } else if day.year() == today.year() {
        day.format("%m-%d").to_string()
    } else {
        day.format("%Y-%m-%d").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn day_headers_get_shorter_the_closer_they_are() {
        let today = date(2026, 11, 10);

        assert_eq!(day_label(date(2026, 11, 10), today), tr!("Today"));
        assert_eq!(day_label(date(2026, 11, 9), today), tr!("Yesterday"));
        assert_eq!(day_label(date(2026, 11, 8), today), "11-08");
        assert_eq!(day_label(date(2025, 11, 8), today), "2025-11-08");
    }
}
