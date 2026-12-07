//! 工具栏布局、换上的图标和存储形态之间的转换。

use bennu_state::StoredPath;

use super::super::unrecognized_settings::UnrecognizedSettings;
use super::super::{
    StoredToolbarIcon, StoredToolbarIconSource, StoredToolbars, StoredUserPreferences,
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
        StoredToolbars {
            top,
            bottom,
            top_second_row,
            bottom_second_row,
            icons: icons
                .entries()
                .filter_map(|(item, icon)| {
                    let icon = match icon {
                        ToolbarIcon::Symbol(symbol) => StoredToolbarIconSource::Symbol {
                            name: symbol_name(*symbol)?.to_owned(),
                        },
                        ToolbarIcon::Picture(path) => StoredToolbarIconSource::Picture {
                            path: StoredPath::from_path(path),
                        },
                    };
                    Some(StoredToolbarIcon {
                        item: item.storage_name(),
                        icon,
                    })
                })
                .collect(),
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
    let mut icons = ToolbarIcons::default();
    let mut icons_dropped = false;
    for stored_icon in &toolbars.icons {
        let icon = match &stored_icon.icon {
            StoredToolbarIconSource::Symbol { name } => {
                symbol_from_name(name).map(ToolbarIcon::Symbol)
            }
            StoredToolbarIconSource::Picture { path } => {
                Some(ToolbarIcon::Picture(path.to_path_buf()))
            }
        };
        let placed = ToolbarItem::from_storage_name(&stored_icon.item)
            .zip(icon)
            .is_some_and(|(item, icon)| icons.set(item, icon));
        icons_dropped |= !placed;
    }
    if dropped || icons_dropped {
        unrecognized.note("toolbars");
    }
    (layout, icons)
}
