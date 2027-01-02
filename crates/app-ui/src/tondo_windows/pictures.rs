//! 各窗口用到的图：图标和主窗口同一套；配色缩略图、程序图标、二维码在快照换上时把没见过的解析一下，用过的留着
//! （翻回来不用再解析）。

use std::cell::RefCell;

use bennu_preview::entry_icons::EntryIcon;
use bennu_theme::icons::IconSymbol;
use bennu_tondo::thumbnails::{Lookup, Thumbnails};
use bennu_ui_types::image::Handle;
use file_core::{ChosenIcon, FolderStyle};
use tondo_ui::{icon, space, Element, Icon, Tone};

use super::app::WindowsApp;
use super::WindowsSnapshot;

#[derive(Default)]
pub(super) struct Pictures {
    pub(super) icons: bennu_tondo::pictures::Pictures,
    /// 配色缩略图：快照里是 SVG 原文。
    thumbnails: Vec<(String, tondo::Svg)>,
    /// 「关于」里的程序图标：第一次要时解码。
    app_icon: Option<tondo::Image>,
    /// 二维码：按链接认。
    qr_codes: Vec<(String, tondo::Svg)>,
    /// 属性窗口顶上那个文件的缩略图：第一次要画时在后台解。
    file_thumbnails: RefCell<Thumbnails>,
}

impl Pictures {
    pub(super) fn learn(&mut self, snapshot: &WindowsSnapshot) {
        self.icons.system_icons.follow(snapshot.icon_theme.as_ref());
        if let Some(settings) = &snapshot.contents.settings {
            let (thumbnails, app_icon) = settings.pictures();
            self.learn_thumbnails(thumbnails);
            if app_icon && self.app_icon.is_none() {
                self.app_icon = crate::app_icon::display_icon_image();
            }
        }
        let contents = &snapshot.contents;
        let local_send = contents.local_send.as_ref().and_then(|each| each.qr_url());
        let send_to_phone = contents
            .send_to_phone
            .as_ref()
            .and_then(|each| each.qr_url());
        self.learn_qr_codes([local_send, send_to_phone].into_iter().flatten());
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
        self.pictures.icons.symbol(symbol)
    }

    /// 文件、文件夹的图标，和主窗口的一样；文件夹设了样式的按样式画。
    pub(super) fn styled_entry_icon(
        &self,
        icon: EntryIcon,
        style: Option<&FolderStyle>,
        size: f32,
    ) -> Element<Self> {
        self.pictures
            .icons
            .styled_entry_icon(icon, style, self.snapshot.dark, size)
    }

    /// 缩略图缓存里做好的一张；还没解好、解不了时没有。
    pub(super) fn file_thumbnail(&self, handle: &Handle) -> Option<tondo::Image> {
        let lookup = self.pictures.file_thumbnails.borrow_mut().lookup(handle);
        match lookup {
            Lookup::Ready(image) => Some(image),
            Lookup::NotYet => None,
            Lookup::Decode { id, path } => {
                self.decode_apart(path, move |app, image| {
                    app.pictures.file_thumbnails.get_mut().decoded(id, image);
                });
                None
            }
        }
    }

    /// 「选择图标」里的一格；解不了的画一个灰的图片图标。
    pub(super) fn icon_to_choose(&self, chosen: &ChosenIcon, size: f32) -> Element<Self> {
        self.pictures.icons.chosen_icon(chosen, size, || {
            icon(self.symbol(IconSymbol::FileImage))
                .size(size)
                .tone(Tone::Faint)
                .into()
        })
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
