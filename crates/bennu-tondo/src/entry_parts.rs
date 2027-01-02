//! 条目画出来的几块。换看法（列表、图标、分栏）时两边都有的（图标、名字、标记）从原来的地方飞到新的地方，只有新看法才有的
//! （日期、大小）淡入（[`tondo_ui::morph`]），所以几种看法画条目都从这里过一道，各块认得出是同一个。

use std::hash::Hash;
use std::path::Path;

use tondo_ui::{morph, morph_tag, Element, Swap};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryPart {
    Icon,
    Name,
    GitMark,
    TagDots,
    /// 名字下面那行小字。
    Facts,
    /// 分栏里文件夹后面的箭头。
    Chevron,
    /// 名称以外的第几种列：列表里的一格，内容里靠右写的。
    Column(usize),
}

/// `area` 里 `path` 这个条目（正在传进来的按落地后的路径）的这一块。`area` 分开同一个窗口里可能看着同一个文件夹的几处（分屏的两个窗格），各飞各的。
pub fn entry_part<S: 'static>(
    area: impl Hash,
    path: &Path,
    part: EntryPart,
    content: impl Into<Element<S>>,
) -> Element<S> {
    let part_of_entry = morph((&area, path, part), content);
    match part {
        EntryPart::Icon => part_of_entry.grown_from((&area, path, PICTURE)).into(),
        EntryPart::Name
        | EntryPart::GitMark
        | EntryPart::TagDots
        | EntryPart::Facts
        | EntryPart::Chevron
        | EntryPart::Column(_) => part_of_entry.keep_size().into(),
    }
}

/// 列表里 `path` 这一行展开的箭头（[`tondo_ui::List::arrows_fly_as`]）：和分栏里的是同一个。
pub fn arrow_tag(area: impl Hash, path: &Path) -> u64 {
    morph_tag((&area, path, EntryPart::Chevron))
}

/// 画廊中间那张大的：换过来时从 `path` 这个条目的图标长大，换走时图标从它缩回去。
pub fn entry_picture<S: 'static>(
    area: impl Hash,
    path: &Path,
    content: impl Into<Element<S>>,
) -> Element<S> {
    let icon = (&area, path, EntryPart::Icon);
    morph((&area, path, PICTURE), content)
        .grown_from(icon)
        .into()
}

/// 画廊里翻到别的条目时，`path` 这张大的从它的小图标长大、换走时小图标从它飞回去（[`entry_picture`] 在 `shown` 里）。
pub fn over_its_icon<S: 'static>(area: impl Hash, path: &Path, shown: Swap<S>) -> Swap<S> {
    shown.homing((&area, path, EntryPart::Icon))
}

const PICTURE: &str = "大图";
