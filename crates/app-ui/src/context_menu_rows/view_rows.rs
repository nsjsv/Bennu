//! 空白处、回收站的菜单末尾管怎么看的几行：「排序方式」「分组方式」「显示方式」。

use std::path::PathBuf;

use bennu_theme::icons::IconSymbol;
use file_core::SortDirection;

use super::{MenuRow, MenuRowKind, MenuSection};
use crate::model::{
    BrowserViewMode, FileGroupingMode, FolderDisplayMessage, ListColumnKind, ListSortPreference,
    Message, RememberedPlace, SortChoice,
};

/// 「排序方式」：对着 `place` 这一个位置，记在它自己名下。和「分组方式」一样，选了菜单留着。
pub(crate) fn sort_row(
    place: &RememberedPlace,
    current: ListSortPreference,
    follows_default: bool,
) -> MenuRow {
    let choice = |label: String, section: MenuSection, checked: bool, choice: SortChoice| MenuRow {
        icon: None,
        label,
        section,
        shortcut: None,
        kind: MenuRowKind::Toggle {
            checked,
            message: Message::FolderDisplay(FolderDisplayMessage::SortChosen(
                place.clone(),
                choice,
            )),
        },
    };
    let mut members = ListColumnKind::SORTABLE
        .into_iter()
        .map(|(column, field)| {
            choice(
                column.label(),
                MenuSection::View,
                field == current.field,
                SortChoice::Field(field),
            )
        })
        .collect::<Vec<_>>();
    for direction in [SortDirection::Ascending, SortDirection::Descending] {
        members.push(choice(
            sort_direction_label(direction),
            MenuSection::SortDirection,
            direction == current.direction,
            SortChoice::Direction(direction),
        ));
    }
    members.push(choice(
        tr!("Use Default Sort"),
        MenuSection::SortDefault,
        follows_default,
        SortChoice::Default,
    ));
    MenuRow {
        icon: Some(IconSymbol::ArrowUpDown),
        label: tr!("Sort By"),
        section: MenuSection::View,
        shortcut: None,
        kind: MenuRowKind::Submenu {
            on_press: None,
            members,
        },
    }
}

pub(crate) fn sort_direction_label(direction: SortDirection) -> String {
    match direction {
        SortDirection::Ascending => tr!("Ascending"),
        SortDirection::Descending => tr!("Descending"),
    }
}

/// 「视图」：选一项就换，菜单留在原地便于接着试别的。
pub(crate) fn view_row(
    views: impl Iterator<Item = BrowserViewMode>,
    current: BrowserViewMode,
) -> MenuRow {
    let members = views.map(|view_mode| {
        let chosen = FolderDisplayMessage::ViewChosen(view_mode);
        display_choice(view_mode.label(), view_mode == current, chosen)
    });
    MenuRow {
        icon: Some(IconSymbol::Grid),
        label: tr!("View"),
        section: MenuSection::View,
        shortcut: None,
        kind: MenuRowKind::Submenu {
            on_press: None,
            members: members.collect(),
        },
    }
}

/// 「分组方式」：选一项只换档，菜单留在原地便于连续切换。
pub(crate) fn grouping_row(place: &RememberedPlace, current: FileGroupingMode) -> MenuRow {
    let members = FileGroupingMode::ALL.map(|mode| {
        let chosen = FolderDisplayMessage::GroupingChosen(place.clone(), mode);
        display_choice(mode.label(), mode == current, chosen)
    });
    MenuRow {
        icon: Some(IconSymbol::List),
        label: tr!("Group By"),
        section: MenuSection::View,
        shortcut: None,
        kind: MenuRowKind::Submenu {
            on_press: None,
            members: members.into(),
        },
    }
}

/// 「显示方式」：`place` 现在看到的这种（视图、排序、分组）还给谁用。打着勾的已经是这样了。
/// `subfolders_too` 是这个文件夹和它的子文件夹是不是都这样显示，回收站没有。
pub(crate) fn display_row(
    place: &RememberedPlace,
    subfolders_too: Option<(PathBuf, bool)>,
    is_default: bool,
    follows_default: bool,
) -> MenuRow {
    let subfolders = subfolders_too.map(|(folder, alike)| {
        let given = FolderDisplayMessage::GivenToSubfolders(folder);
        display_choice(tr!("Same for Subfolders"), alike, given)
    });
    let made_default = FolderDisplayMessage::MadeDefault(place.clone());
    let forgotten = FolderDisplayMessage::Forgotten(place.clone());
    let members = subfolders
        .into_iter()
        .chain([
            display_choice(tr!("Make This the Default"), is_default, made_default),
            display_choice(tr!("Use the Default"), follows_default, forgotten),
        ])
        .collect();
    MenuRow {
        icon: Some(IconSymbol::Eye),
        label: tr!("Display Style"),
        section: MenuSection::View,
        shortcut: None,
        kind: MenuRowKind::Submenu {
            on_press: None,
            members,
        },
    }
}

fn display_choice(label: String, checked: bool, message: FolderDisplayMessage) -> MenuRow {
    MenuRow {
        icon: None,
        label,
        section: MenuSection::View,
        shortcut: None,
        kind: MenuRowKind::Toggle {
            checked,
            message: Message::FolderDisplay(message),
        },
    }
}
