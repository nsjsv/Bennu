//! 预览文案用的格式化。文件大小只有 `bennu_localization` 一份实现，这里转出去，
//! 预览各处的既有调用路径不变。

pub use bennu_localization::{format_duration, format_file_size, format_file_size_compact};

use std::fmt::Display;
use std::time::SystemTime;

use bennu_localization::tr;
use chrono::{DateTime, Datelike, Local, TimeDelta, TimeZone, Utc};
use file_core::{DirectoryEntry, FileKind, InvalidEntryName};

use crate::type_words::file_type_words;

/// 属性窗口与右侧信息区的"类型"一栏，绘制时按当前语言取。
pub fn file_kind_label(kind: FileKind) -> String {
    match kind {
        FileKind::Directory => tr!("Folder"),
        FileKind::File => tr!("File"),
        FileKind::Symlink => tr!("Symbolic Link"),
        FileKind::Other => tr!("Other"),
    }
}

/// 列表“类型”一栏：文件按后缀说是哪一种（[`crate::type_words`]），坏链接单独说。
pub fn entry_kind_label(entry: &DirectoryEntry) -> String {
    match entry.kind() {
        FileKind::Directory => tr!("Folder"),
        FileKind::File => file_type_words(&entry.name().to_string_lossy()),
        FileKind::Symlink if entry.is_broken_symlink() => tr!("Broken Link"),
        FileKind::Symlink => tr!("Link"),
        FileKind::Other => tr!("Other"),
    }
}

/// 显示用的时间：本机时区（跟着系统的 `TZ`、`/etc/localtime` 走，系统改了时区不用重启）。
pub fn format_system_time(time: SystemTime) -> String {
    format_time_in(time, &Local)
}

const HALF_A_YEAR: TimeDelta = TimeDelta::days(180);

/// 列表、树里写的时间：今天、昨天说成字，今年的、半年以内的写月日（刚过了年，上个月的照样看得到几点），更早的只写到天，
/// 一眼看得出是哪天。年份、秒这些省掉的，用的地方让指针停一会儿看得到全的（[`format_system_time`]）。
pub fn short_time(time: SystemTime) -> String {
    short_time_in(time, SystemTime::now(), &Local)
}

fn short_time_in<Zone: TimeZone>(time: SystemTime, now: SystemTime, zone: &Zone) -> String
where
    Zone::Offset: Display,
{
    let [time, now] = [time, now].map(|at| DateTime::<Utc>::from(at).with_timezone(zone));
    let (day, today) = (time.date_naive(), now.date_naive());
    let written = if day == today {
        tr!("Today %H:%M")
    } else if today.pred_opt() == Some(day) {
        tr!("Yesterday %H:%M")
    } else if day.year() == today.year()
        || (TimeDelta::zero()..HALF_A_YEAR).contains(&(today - day))
    {
        tr!("%b %-d, %H:%M")
    } else {
        tr!("%b %-d, %Y")
    };
    time.format(&written).to_string()
}

pub fn format_time_in<Zone: TimeZone>(time: SystemTime, zone: &Zone) -> String
where
    Zone::Offset: Display,
{
    DateTime::<Utc>::from(time)
        .with_timezone(zone)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

/// 名字不能用的原因，短标签（批量重命名、高级新建、文件选择器的新建文件夹共用）。
pub fn invalid_entry_name_label(reason: InvalidEntryName) -> String {
    match reason {
        InvalidEntryName::Empty => tr!("Empty name"),
        InvalidEntryName::CurrentDirectory | InvalidEntryName::ParentDirectory => {
            tr!("Reserved name")
        }
        InvalidEntryName::ContainsSlash => tr!("Contains \"/\""),
        InvalidEntryName::ContainsNul => tr!("Contains NUL"),
    }
}

#[cfg(test)]
mod tests {
    use chrono_tz::Asia::Shanghai;

    use super::*;

    /// 今天、昨天按当地的日子算，不是过了多少小时；去年的写上年份。
    #[test]
    fn a_short_time_says_which_day_it_was() {
        let at = |text: &str| {
            let local = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap();
            SystemTime::from(Shanghai.from_local_datetime(&local).unwrap())
        };
        let now = at("2027-01-02 00:30");
        for (time, expected) in [
            ("2027-01-02 00:05", "Today 00:05"),
            ("2027-01-01 23:59", "Yesterday 23:59"),
            ("2027-01-02 09:00", "Today 09:00"),
            ("2027-03-05 08:07", "Mar 5, 08:07"),
            ("2026-12-31 21:00", "Dec 31, 21:00"),
            ("2026-07-07 21:00", "Jul 7, 21:00"),
            ("2026-07-04 21:00", "Jul 4, 2026"),
            ("2028-01-01 21:00", "Jan 1, 2028"),
        ] {
            assert_eq!(short_time_in(at(time), now, &Shanghai), expected);
        }
    }
}
