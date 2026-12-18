//! 主窗口用到的图：线条图标、彩色文件图标。画到时才解析，之后一直留着：种类是程序自带的那些，有上限。

use std::cell::RefCell;
use std::collections::HashMap;

use bennu_preview::entry_icons::EntryIcon;
use bennu_theme::file_icons::FileIcon;
use bennu_theme::icons::IconSymbol;
use tondo_ui::{space, Element, Icon};

use super::MainShell;
use crate::tondo_windows::{parse_file_icon, parse_symbol};

#[derive(Default)]
pub(super) struct Pictures {
    symbols: RefCell<Vec<(IconSymbol, Icon)>>,
    file_icons: RefCell<HashMap<FileIcon, Option<tondo::Svg>>>,
}

impl Pictures {
    pub(super) fn symbol(&self, symbol: IconSymbol) -> Icon {
        let mut symbols = self.symbols.borrow_mut();
        if let Some((_, icon)) = symbols.iter().find(|(each, _)| *each == symbol) {
            return icon.clone();
        }
        let icon = parse_symbol(symbol);
        symbols.push((symbol, icon.clone()));
        icon
    }

    /// 文件、文件夹的图标：彩色的按深浅取那一款，单色的是线条图标。
    pub(super) fn entry_icon(&self, icon: EntryIcon, dark: bool, size: f32) -> Element<MainShell> {
        match icon {
            EntryIcon::Colored(icon) => {
                let icon = icon.for_dark_theme(dark);
                let svg = self
                    .file_icons
                    .borrow_mut()
                    .entry(icon)
                    .or_insert_with(|| parse_file_icon(icon))
                    .clone();
                match svg {
                    Some(svg) => tondo_ui::svg(svg).width(size).height(size).into(),
                    None => space(size, size).into(),
                }
            }
            EntryIcon::Monochrome(symbol) => tondo_ui::icon(self.symbol(symbol)).size(size).into(),
        }
    }
}
