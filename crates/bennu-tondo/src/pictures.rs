//! 窗口里用到的图：线条图标、彩色文件图标。画到时才解析，之后一直留着：种类是程序自带的那些，有上限。

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

use bennu_preview::entry_icons::EntryIcon;
use bennu_theme::file_icons::{FileIcon, FolderMotive};
use bennu_theme::icons::IconSymbol;
use tondo_ui::{space, Element, Icon};

#[derive(Default)]
pub struct Pictures {
    symbols: RefCell<Vec<(IconSymbol, Icon)>>,
    pub(crate) file_icons: RefCell<HashMap<FileIcon, Option<tondo::Svg>>>,
    /// 文件夹上的小图案（[`crate::entry_looks`]）。
    pub(crate) motives: RefCell<HashMap<FolderMotive, Option<tondo::Svg>>>,
    /// 标签圆点的圆。
    pub(crate) dot: OnceCell<Option<tondo::Svg>>,
    pub verification: crate::VerificationIcons,
}

impl Pictures {
    pub fn symbol(&self, symbol: IconSymbol) -> Icon {
        let mut symbols = self.symbols.borrow_mut();
        if let Some((_, icon)) = symbols.iter().find(|(each, _)| *each == symbol) {
            return icon.clone();
        }
        let icon = parse_symbol(symbol);
        symbols.push((symbol, icon.clone()));
        icon
    }

    /// 文件、文件夹的图标：彩色的按深浅取那一款，单色的是线条图标。
    pub fn entry_icon<A: 'static>(&self, icon: EntryIcon, dark: bool, size: f32) -> Element<A> {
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

/// 程序自带的线条图标。解析不了（不该有）的记下来，画成齿轮，不拦着别的。
#[allow(clippy::disallowed_methods, reason = "程序自带的图标 SVG")]
pub fn parse_symbol(symbol: IconSymbol) -> Icon {
    match tondo::Svg::parse(symbol.bytes()) {
        Ok(svg) => Icon::Svg(svg),
        Err(error) => {
            tracing::error!(?symbol, %error, "a bundled icon could not be parsed");
            Icon::Settings
        }
    }
}

/// 程序自带的彩色文件图标；解析不了（不该有）的记下来，空着不画，不拦着别的。
#[allow(clippy::disallowed_methods, reason = "程序自带的文件图标 SVG")]
pub fn parse_file_icon(icon: FileIcon) -> Option<tondo::Svg> {
    match tondo::Svg::parse(icon.svg_bytes()) {
        Ok(svg) => Some(svg),
        Err(error) => {
            tracing::error!(?icon, %error, "a bundled file icon could not be parsed");
            None
        }
    }
}
