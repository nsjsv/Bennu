//! 书架：侧栏顶上左边的一小块。空着时是一个托盘；拖着文件时亮起来、拉开写着「放到书架」；放上来的叠成一摞，后面写几个。点它
//! 在下面列出来，按住能整摞拖走。

use bennu_preview::entry_icons::file_entry_icon;
use bennu_theme::icons::IconSymbol;
use file_core::DirectoryEntry;
use tondo_ui::{
    button, column, come_and_go, container, drop_area, fill, fluid, gathering, icon, icon_button,
    image, item, paragraph, pile, popover, row, scroll, space, swap, text, tooltip, Align, Corner,
    Edges, Element, Fit, Length, TextSize, Tone, CONTROL_HEIGHT,
};

use super::MainShell;
use crate::app::shelf::{Shelf, ShelfMessage};
use crate::app::FileBrowser;
use crate::model::{FileDropTarget, Message};
use crate::search_result_text::location_text;
use crate::thumbnail_cache::LIST_THUMBNAIL_EDGE;

/// 托盘、一摞里的一张各占多大，离左边多远（逻辑像素）：正中和下面侧栏各项的图标在一条竖线上。
const CARD: f32 = 26.0;
const INSET: f32 = tondo_ui::nav_sizes::AXIS - CARD / 2.0;
const TRAY: f32 = 20.0;
/// 卡片上的缩略图四边留一圈白，像洗出来的照片；类型图标再小一点。
const CARD_FACE: Face = Face {
    side: 22.0,
    icon: 18.0,
};
const ROW_FACE: Face = Face {
    side: 32.0,
    icon: 24.0,
};
/// 卡片的影子多散，浅浅一层，只为分得清叠着的两张。
const CARD_SHADOW: f32 = 2.0;
const LABEL_GAP: f32 = 8.0;
/// 后面写着字时离右边多远：字比图标轻，近一点看着两头才一样。
const LABEL_INSET: f32 = 10.0;
/// 空着时、放着东西时、等着接时各要多宽（逻辑像素）：侧栏收着时按它给顶上那一条留地方。
pub(super) const EMPTY_WIDTH: f32 = 2.0 * INSET + CARD;
const HOLDING_WIDTH: f32 = 96.0;
const AWAITING_WIDTH: f32 = 124.0;

/// 展开的那一列多宽、最多多高（逻辑像素）。
const LIST_WIDTH: f32 = 320.0;
const LIST_MAX_HEIGHT: f32 = 320.0;
const EMPTY_HINT_WIDTH: f32 = 220.0;

/// 一个文件的样子占多大见方，画类型图标时图标多大（逻辑像素）。
#[derive(Clone, Copy)]
struct Face {
    side: f32,
    icon: f32,
}

fn awaits_drop(shell: &MainShell) -> bool {
    let takes = |origin| shell.browser.shelf_takes(origin).files;
    shell.files_over.is_some_and(takes)
}

pub(super) fn wanted_width(shell: &MainShell) -> f32 {
    match (awaits_drop(shell), shell.browser.shelf.items().is_empty()) {
        (true, _) => AWAITING_WIDTH,
        (false, true) => EMPTY_WIDTH,
        (false, false) => HOLDING_WIDTH,
    }
}

pub(super) fn shelf(shell: &MainShell) -> Element<MainShell> {
    let shelf = &shell.browser.shelf;
    let items = shelf.items();
    let awaiting = awaits_drop(shell);
    let face = item(fluid(face(shell, shelf, awaiting)))
        .on_press(|shell: &mut MainShell| shell.dispatch(Message::Shelf(ShelfMessage::Pressed)));
    let face = match items.is_empty() {
        true => face,
        false => face.drag(|shell: &mut MainShell| shell.drag_out(FileBrowser::drag_shelf)),
    };
    let shelf = popover(
        tooltip(face, tr!("Shelf")),
        shelf.is_open().then(|| match items.is_empty() {
            true => empty_hint(shell),
            false => shelved(shell, shelf),
        }),
    )
    .on_dismiss(|shell: &mut MainShell| shell.dispatch(Message::Shelf(ShelfMessage::Dismissed)));
    drop_area(
        shelf,
        |shell: &MainShell, origin| shell.browser.shelf_takes(origin),
        |shell: &mut MainShell, content, origin| {
            shell.dispatch(Message::Dropped(FileDropTarget::Shelf, content, origin));
        },
    )
    .lit(Corner::Control)
    .awaiting(awaiting)
    .into()
}

/// 露在外面的：托盘或者一摞，后面是「放到书架」或者几个。等着接的时候一摞收拢成一张，字放得下，接住了再摊开。
fn face(shell: &MainShell, shelf: &Shelf, awaiting: bool) -> Element<MainShell> {
    let items = shelf.items();
    let mark = match shelf.piled() {
        [] => {
            let tone = match awaiting {
                true => Tone::AccentInk,
                false => Tone::Text,
            };
            let tray = icon(shell.pictures.symbol(IconSymbol::Inbox));
            container(tray.size(TRAY).tone(tone))
                .center()
                .width(CARD)
                .height(CARD)
                .into()
        }
        piled @ [.., last] => {
            let shown = match awaiting {
                true => std::slice::from_ref(last),
                false => piled,
            };
            let card = |item: &DirectoryEntry| {
                let card = container(picture(shell, item, CARD_FACE))
                    .center()
                    .background(Tone::Popover)
                    .corner(Corner::Tip)
                    .border(Tone::Outline, 1.0)
                    .shadow(CARD_SHADOW)
                    .width(CARD)
                    .height(CARD);
                Element::from(card).key(item.path())
            };
            pile(shown.iter().map(card).collect()).into()
        }
    };
    let mark = swap(Element::key(mark, items.is_empty())).fading_in();
    let label = match (awaiting, items.len()) {
        (true, _) => Some(text(tr!("Drop in")).tone(Tone::AccentInk).width(fill())),
        (false, 0) => None,
        (false, count) => Some(text(count.to_string()).tone(Tone::Muted)),
    };
    let right = match label {
        Some(_) => LABEL_INSET,
        None => INSET,
    };
    let label = label.map(|label| {
        let left = Edges {
            left: LABEL_GAP,
            ..Edges::ZERO
        };
        Element::from(container(label).padding(left)).key((awaiting, items.len()))
    });
    let width = match awaiting {
        true => fill(),
        false => Length::Hug,
    };
    row![mark, come_and_go(label)]
        .align(Align::Center)
        .padding(Edges {
            left: INSET,
            right,
            ..Edges::ZERO
        })
        .width(width)
        .height(CONTROL_HEIGHT)
        .into()
}

/// 图片、视频是它的缩略图，裁成方的铺满；还没做好的、别的文件是类型图标。
fn picture(shell: &MainShell, item: &DirectoryEntry, face: Face) -> Element<MainShell> {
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

fn empty_hint(shell: &MainShell) -> Element<MainShell> {
    column![
        icon(shell.pictures.symbol(IconSymbol::Inbox))
            .size(28.0)
            .tone(Tone::Muted),
        paragraph(tr!(
            "Drag files here to keep them at hand, then go to another folder and take them all out at once."
        ))
        .tone(Tone::Muted)
        .align(Align::Center),
    ]
    .gap(10.0)
    .align(Align::Center)
    .padding(8.0)
    .width(EMPTY_HINT_WIDTH)
    .into()
}

/// 放着的一个个，刚放上来的在最上面；下面两个按钮把它们全拿到现在看着的文件夹。
fn shelved(shell: &MainShell, shelf: &Shelf) -> Element<MainShell> {
    let (items, listed) = (shelf.items(), shelf.listed());
    let title = text(tr!("Shelf"))
        .size(TextSize::Heading)
        .weight(tondo::FontWeight::Semibold);
    let clear = button(tr!("Clear list"))
        .plain()
        .on_press(|shell: &mut MainShell| shell.dispatch(Message::Shelf(ShelfMessage::Cleared)));
    let mut rows: Vec<Element<MainShell>> = listed
        .iter()
        .rev()
        .map(|item| shelved_row(shell, item))
        .collect();
    if items.len() > listed.len() {
        let left_out = tr!("and %1 more", items.len() - listed.len());
        let left_out = text(left_out).size(TextSize::Caption).tone(Tone::Muted);
        rows.push(Element::from(left_out).key("没列的"));
    }
    // 回收站、搜索结果这些不是文件夹的地方放不进。
    let is_folder = shell.browser.paste_target().is_some();
    let bring = |label: String, message: ShelfMessage| {
        let bring = button(label).width(fill());
        match is_folder {
            true => bring.on_press(move |shell: &mut MainShell| {
                shell.dispatch(Message::Shelf(message.clone()));
            }),
            false => bring,
        }
    };
    column![
        row![
            title,
            space(8, 0),
            text(items.len().to_string()).tone(Tone::Muted),
            space(fill(), 0),
            clear,
        ]
        .align(Align::Center)
        .width(fill()),
        container(scroll(gathering(rows)).height(Length::Hug)).max_height(LIST_MAX_HEIGHT),
        row![
            bring(tr!("Copy Here"), ShelfMessage::CopyHerePressed),
            bring(tr!("Move Here"), ShelfMessage::MoveHerePressed).primary(),
        ]
        .gap(8.0)
        .width(fill()),
    ]
    .gap(10.0)
    .width(LIST_WIDTH)
    .into()
}

/// 一个：图标、名字、它在哪个文件夹，后面是拿下来；按住能只拖走它。
fn shelved_row(shell: &MainShell, shelved: &DirectoryEntry) -> Element<MainShell> {
    let folder = location_text(shelved.path(), &shell.browser.home_dir);
    let words = column![
        text(shelved.name().to_string_lossy())
            .elide_middle()
            .width(fill()),
        text(folder)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .elide_middle()
            .width(fill()),
    ];
    let taken_off = shelved.path().to_path_buf();
    let take_off = icon_button(shell.pictures.symbol(IconSymbol::Close)).on_press(
        move |shell: &mut MainShell| {
            let taken_off = taken_off.clone();
            shell.dispatch(Message::Shelf(ShelfMessage::TakenOff(taken_off)));
        },
    );
    let line = row![
        picture(shell, shelved, ROW_FACE),
        words.width(fill()),
        tooltip(take_off, tr!("Remove")),
    ]
    .gap(10.0)
    .align(Align::Center)
    .padding(Edges::symmetric(4.0, 0.0))
    .width(fill());
    let dragged = shelved.clone();
    let line = item(line).drag(move |shell: &mut MainShell| {
        shell.drag_out(|browser| browser.drag_off_shelf(&dragged))
    });
    Element::from(line).key(shelved.path())
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
