//! 单独拿出来说的文件长什么样：书架上的、对话框里问到的。

use bennu_preview::entry_icons::file_entry_icon;
use file_core::DirectoryEntry;
use tondo_ui::{container, image, swap, Corner, Element, Fit, Tone};

use super::MainShell;
use crate::thumbnail_cache::LIST_THUMBNAIL_EDGE;

/// 卡片四边留的一圈白，像洗出来的照片（逻辑像素）。
const RIM: f32 = 2.0;
/// 卡片的影子多散，浅浅一层，只为分得清叠着的两张。
const SHADOW: f32 = 2.0;

/// 一个文件的样子占多大见方，画类型图标时图标多大（逻辑像素）。
#[derive(Clone, Copy)]
pub(super) struct Face {
    pub(super) side: f32,
    pub(super) icon: f32,
}

/// `side` 见方的一张卡片，能叠成一摞（[`tondo_ui::pile`]）。
pub(super) fn card(shell: &MainShell, item: &DirectoryEntry, side: f32) -> Element<MainShell> {
    let face = Face {
        side: side - 2.0 * RIM,
        icon: (side * 0.7).round(),
    };
    let card = container(picture(shell, item, face))
        .center()
        .background(Tone::Popover)
        .corner(Corner::Tip)
        .border(Tone::Outline, 1.0)
        .shadow(SHADOW)
        .width(side)
        .height(side);
    Element::from(card).key(item.path())
}

/// 图片、视频是它的缩略图，裁成方的铺满；还没做好的、别的文件是类型图标。
pub(super) fn picture(shell: &MainShell, item: &DirectoryEntry, face: Face) -> Element<MainShell> {
    let browser = &shell.browser;
    let thumbnail = shell.entry_thumbnail(item, LIST_THUMBNAIL_EDGE);
    let is_thumbnail = thumbnail.is_some();
    let picture = match thumbnail {
        Some(thumbnail) => image(thumbnail)
            .fit(Fit::Cover)
            .corner(Corner::Tip)
            .width(face.side)
            .height(face.side)
            .into(),
        None => {
            let icon = shell.pictures.styled_entry_icon(
                file_entry_icon(browser.user_config().file_icon_style, item),
                item.folder_style(),
                browser.is_dark(),
                face.icon,
            );
            container(icon)
                .center()
                .width(face.side)
                .height(face.side)
                .into()
        }
    };
    let picture = swap(Element::key(picture, is_thumbnail))
        .crossfading()
        .into();
    shell.pictures.with_link_badge(picture, item, face.side)
}
