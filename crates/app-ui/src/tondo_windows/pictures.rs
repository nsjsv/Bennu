//! 各窗口用到的图：线条图标、彩色文件图标、配色缩略图、程序图标、二维码。快照换上时把没见过的解析一下，用过的
//! 留着（换深浅、翻回来不用再解析）。

use bennu_preview::entry_icons::EntryIcon;
use bennu_theme::file_icons::FileIcon;
use bennu_theme::icons::IconSymbol;
use tondo_ui::{space, Element, Icon};

use super::app::WindowsApp;
use super::WindowsSnapshot;

#[derive(Default)]
pub(super) struct Pictures {
    symbols: Vec<(IconSymbol, Icon)>,
    /// 配色缩略图：快照里是 SVG 原文。
    thumbnails: Vec<(String, tondo::Svg)>,
    /// 「关于」里的程序图标：第一次要时解码。
    app_icon: Option<tondo::Image>,
    /// 彩色文件图标（按深浅取好的那一款）。
    file_icons: Vec<(FileIcon, tondo::Svg)>,
    /// 二维码：按链接认。
    qr_codes: Vec<(String, tondo::Svg)>,
}

impl Pictures {
    pub(super) fn learn(&mut self, snapshot: &WindowsSnapshot) {
        if let Some(settings) = &snapshot.settings {
            let (symbols, thumbnails, app_icon) = settings.pictures();
            self.learn_symbols(symbols);
            self.learn_thumbnails(thumbnails);
            if app_icon && self.app_icon.is_none() {
                self.app_icon = crate::app_icon::display_icon_image();
            }
        }
        if let Some(properties) = &snapshot.properties {
            self.learn_symbols(properties.symbols());
            let dark = snapshot.dark;
            self.learn_file_icons(
                properties
                    .file_icons()
                    .map(|icon| icon.for_dark_theme(dark)),
            );
        }
        if let Some(local_send) = &snapshot.local_send {
            self.learn_symbols(local_send.symbols());
        }
        if let Some(send_to_phone) = &snapshot.send_to_phone {
            self.learn_symbols(send_to_phone.symbols());
        }
        let local_send = snapshot.local_send.as_ref().and_then(|each| each.qr_url());
        let send_to_phone = snapshot
            .send_to_phone
            .as_ref()
            .and_then(|each| each.qr_url());
        self.learn_qr_codes([local_send, send_to_phone].into_iter().flatten());
    }

    fn learn_symbols(&mut self, wanted: impl IntoIterator<Item = IconSymbol>) {
        for each in wanted {
            if !self.symbols.iter().any(|(symbol, _)| *symbol == each) {
                self.symbols.push((each, parse_symbol(each)));
            }
        }
    }

    #[allow(clippy::disallowed_methods, reason = "程序自己按配色生成的 SVG")]
    fn learn_thumbnails<'a>(&mut self, wanted: impl IntoIterator<Item = &'a String>) {
        for source in wanted {
            if self.thumbnails.iter().any(|(each, _)| each == source) {
                continue;
            }
            if let Ok(svg) = tondo::Svg::parse(source.as_bytes()) {
                self.thumbnails.push((source.clone(), svg));
            }
        }
    }

    fn learn_file_icons(&mut self, wanted: impl IntoIterator<Item = FileIcon>) {
        for each in wanted {
            if self.file_icons.iter().any(|(icon, _)| *icon == each) {
                continue;
            }
            if let Some(svg) = parse_file_icon(each) {
                self.file_icons.push((each, svg));
            }
        }
    }

    /// 二维码只留正在显示的：换了地址、会话结束就不用了。
    #[allow(clippy::disallowed_methods, reason = "程序自己按链接生成的 SVG")]
    fn learn_qr_codes<'a>(&mut self, shown: impl Iterator<Item = &'a str> + Clone) {
        self.qr_codes
            .retain(|(url, _)| shown.clone().any(|each| each == url));
        for url in shown {
            if self.qr_codes.iter().any(|(each, _)| each == url) {
                continue;
            }
            if let Ok(svg) = tondo::Svg::parse(local_send::qr_svg(url).as_bytes()) {
                self.qr_codes.push((url.to_owned(), svg));
            }
        }
    }
}

impl WindowsApp {
    /// 主窗口同一套的线条图标。
    pub(super) fn symbol(&self, symbol: IconSymbol) -> Icon {
        self.pictures
            .symbols
            .iter()
            .find(|(each, _)| *each == symbol)
            .map_or(Icon::Settings, |(_, icon)| icon.clone())
    }

    /// 文件、文件夹的图标：彩色的是主窗口那套 SVG（按深浅取），单色的是线条图标。
    pub(super) fn entry_icon(&self, icon: EntryIcon, size: f32) -> Element<Self> {
        match icon {
            EntryIcon::Colored(icon) => {
                let icon = icon.for_dark_theme(self.snapshot.dark);
                let known = self
                    .pictures
                    .file_icons
                    .iter()
                    .find(|(each, _)| *each == icon);
                match known {
                    Some((_, svg)) => tondo_ui::svg(svg.clone()).width(size).height(size).into(),
                    None => space(size, size).into(),
                }
            }
            EntryIcon::Monochrome(symbol) => tondo_ui::icon(self.symbol(symbol)).size(size).into(),
        }
    }

    /// 配色缩略图。
    pub(super) fn thumbnail(&self, source: &str, (width, height): (f32, f32)) -> Element<Self> {
        match self
            .pictures
            .thumbnails
            .iter()
            .find(|(each, _)| each == source)
        {
            Some((_, svg)) => tondo_ui::svg(svg.clone())
                .width(width)
                .height(height)
                .into(),
            None => space(width, height).into(),
        }
    }

    /// 「关于」里的程序图标。
    pub(super) fn app_icon(&self, side: f32) -> Element<Self> {
        match &self.pictures.app_icon {
            Some(image) => tondo_ui::image(image.clone())
                .width(side)
                .height(side)
                .into(),
            None => space(side, side).into(),
        }
    }

    /// 链接的二维码，`side` 见方。
    pub(super) fn qr_code(&self, url: &str, side: f32) -> Element<Self> {
        match self.pictures.qr_codes.iter().find(|(each, _)| each == url) {
            Some((_, svg)) => tondo_ui::svg(svg.clone()).width(side).height(side).into(),
            None => space(side, side).into(),
        }
    }
}

/// 程序自带的线条图标。
#[allow(clippy::disallowed_methods, reason = "程序自带的图标 SVG")]
pub(crate) fn parse_symbol(symbol: IconSymbol) -> Icon {
    tondo::Svg::parse(symbol.bytes()).map_or(Icon::Settings, Icon::Svg)
}

/// 程序自带的彩色文件图标；解析不了（不该有）的那个空着不画，不拦着别的。
#[allow(clippy::disallowed_methods, reason = "程序自带的文件图标 SVG")]
pub(crate) fn parse_file_icon(icon: FileIcon) -> Option<tondo::Svg> {
    tondo::Svg::parse(icon.svg_bytes()).ok()
}
