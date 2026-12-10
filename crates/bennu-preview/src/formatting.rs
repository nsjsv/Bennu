//! 预览文案用的格式化。文件大小只有 `bennu_localization` 一份实现，这里转出去，
//! 预览各处的既有调用路径不变。

pub use bennu_localization::{format_duration, format_file_size, format_file_size_compact};

use std::fmt::Display;
use std::time::SystemTime;

use bennu_localization::tr;
use chrono::{DateTime, Local, TimeZone, Utc};
use file_core::{DirectoryEntry, FileKind, InvalidEntryName};

/// 属性窗口与右侧信息区的"类型"一栏，绘制时按当前语言取。
pub fn file_kind_label(kind: FileKind) -> String {
    match kind {
        FileKind::Directory => tr!("Folder"),
        FileKind::File => tr!("File"),
        FileKind::Symlink => tr!("Symbolic Link"),
        FileKind::Other => tr!("Other"),
    }
}

/// 列表“类型”一栏：坏链接单独说。
pub fn entry_kind_label(entry: &DirectoryEntry) -> String {
    match entry.kind() {
        FileKind::Directory => tr!("Folder"),
        FileKind::File => tr!("File"),
        FileKind::Symlink if entry.is_broken_symlink() => tr!("Broken Link"),
        FileKind::Symlink => tr!("Link"),
        FileKind::Other => tr!("Other"),
    }
}

/// 显示用的时间：本机时区（跟着系统的 `TZ`、`/etc/localtime` 走，系统改了时区不用重启）。
pub fn format_system_time(time: SystemTime) -> String {
    format_time_in(time, &Local)
}

/// [`format_time_in`] 写出来的样子，给列表的时间列量下限。
pub const WIDEST_TIME: &str = "0000-00-00 00:00:00";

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
    use super::*;

    #[test]
    fn the_widest_time_has_the_shape_of_a_written_time() {
        let written = format_time_in(SystemTime::UNIX_EPOCH, &Utc);

        assert_eq!(written, "1970-01-01 00:00:00");
        assert!(written
            .chars()
            .zip(WIDEST_TIME.chars())
            .all(|(written, widest)| written.is_ascii_digit() == widest.is_ascii_digit()));
        assert_eq!(written.len(), WIDEST_TIME.len());
    }
}
