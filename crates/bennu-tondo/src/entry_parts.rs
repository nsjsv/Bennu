//! 条目画出来的几块。换看法（列表、图标、分栏）时两边都有的（图标、名字、标记）从原来的地方飞到新的地方，只有新看法才有的
//! （日期、大小）淡入（[`tondo_ui::morph`]），所以几种看法画条目都从这里过一道，各块认得出是同一个。

use std::hash::Hash;

use file_core::DirectoryEntry;
use tondo_ui::{morph, Element};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryPart {
    Icon,
    Name,
    GitMark,
    TagDots,
    /// 分栏里文件夹后面的箭头。
    Chevron,
    /// 列表里名称以外的第几种列。
    Column(usize),
}

/// `area` 里 `entry` 的这一块。`area` 分开同一个窗口里可能看着同一个文件夹的几处（分屏的两个窗格），各飞各的。
pub fn entry_part<S: 'static>(
    area: impl Hash,
    entry: &DirectoryEntry,
    part: EntryPart,
    content: impl Into<Element<S>>,
) -> Element<S> {
    let part_of_entry = morph((area, entry.path(), part), content);
    match part {
        EntryPart::Icon => part_of_entry.into(),
        EntryPart::Name
        | EntryPart::GitMark
        | EntryPart::TagDots
        | EntryPart::Chevron
        | EntryPart::Column(_) => part_of_entry.keep_size().into(),
    }
}
