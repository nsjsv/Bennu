//! 工具栏布局、换上的图标和存储形态之间的转换。

use bennu_state::StoredPath;
use file_core::ChosenIcon;

use super::super::unrecognized_settings::UnrecognizedSettings;
use super::super::{
    StoredThemedToolbarIcon, StoredToolbarIcon, StoredToolbarIconSource, StoredToolbars,
    StoredUserPreferences,
};
use super::UserPreferences;
use crate::toolbar::{
    symbol_from_name, symbol_name, ToolbarBar, ToolbarIcon, ToolbarIcons, ToolbarItem,
    ToolbarLayout,
};

/// 布局和默认一样、也没换过图标就不存：以后默认改了，没动过（或恢复了默认）的人跟着变。
pub(super) fn stored_toolbars(
    layout: &ToolbarLayout,
    icons: &ToolbarIcons,
) -> Option<StoredToolbars> {
    (*layout != ToolbarLayout::default() || !icons.is_empty()).then(|| {
        let [top, top_second_row] = layout.storage_names(ToolbarBar::Top);
        let [bottom, bottom_second_row] = layout.storage_names(ToolbarBar::Bottom);
        let mut stored_icons = Vec::new();
        let mut themed_icons = Vec::new();
        for (item, icon) in icons.entries() {
            let item = item.storage_name();
            let icon = match icon {
                ToolbarIcon::Symbol(symbol) => StoredToolbarIconSource::Symbol {
                    name: symbol_name(*symbol)
                        .expect("换得上的都是能挑的，有名字")
                        .to_owned(),
                },
                ToolbarIcon::Chosen(ChosenIcon::Picture(path)) => {
                    StoredToolbarIconSource::Picture {
                        path: StoredPath::from_path(path),
                    }
                }
                ToolbarIcon::Chosen(ChosenIcon::Themed(name)) => {
                    let name = name.to_string();
                    themed_icons.push(StoredThemedToolbarIcon { item, name });
                    continue;
                }
            };
            stored_icons.push(StoredToolbarIcon { item, icon });
        }
        StoredToolbars {
            top,
            bottom,
            top_second_row,
            bottom_second_row,
            icons: stored_icons,
            themed_icons,
        }
    })
}

pub(super) fn toolbars_from_stored(
    stored: &StoredUserPreferences,
    default: &UserPreferences,
    unrecognized: &mut UnrecognizedSettings,
) -> (ToolbarLayout, ToolbarIcons) {
    let Some(toolbars) = &stored.toolbars else {
        return (default.toolbars.clone(), default.toolbar_icons.clone());
    };
    let (layout, dropped) = ToolbarLayout::from_storage_names(
        [&toolbars.top, &toolbars.top_second_row],
        [&toolbars.bottom, &toolbars.bottom_second_row],
    );
    let stored_icons = toolbars.icons.iter().map(|stored| {
        let icon = match &stored.icon {
            StoredToolbarIconSource::Symbol { name } => {
                symbol_from_name(name).map(ToolbarIcon::Symbol)
            }
            StoredToolbarIconSource::Picture { path } => {
                let picture = ChosenIcon::Picture(path.to_path_buf());
                Some(ToolbarIcon::Chosen(picture))
            }
        };
        (&stored.item, icon)
    });
    let themed_icons = toolbars.themed_icons.iter().map(|stored| {
        let icon = ChosenIcon::themed(&stored.name).map(ToolbarIcon::Chosen);
        (&stored.item, icon)
    });
    let mut icons = ToolbarIcons::default();
    let mut icons_dropped = false;
    for (item, icon) in stored_icons.chain(themed_icons) {
        let placed = ToolbarItem::from_storage_name(item)
            .zip(icon)
            .is_some_and(|(item, icon)| icons.set(item, icon));
        icons_dropped |= !placed;
    }
    if dropped || icons_dropped {
        unrecognized.note("toolbars");
    }
    (layout, icons)
}
