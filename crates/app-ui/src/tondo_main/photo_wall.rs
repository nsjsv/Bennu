//! 照片墙：照片、视频按各自的长宽比拼满一行行，不裁成方的，也不写名字，指针停上去、选中了才在底边浮出来。文件夹、别的文件是
//! 一张张方卡片，和照片排在一起。就地展开的文件夹里的接在它后面，和画廊一样。

use std::num::NonZeroUsize;
use std::ops::Range;
use std::rc::Rc;

use bennu_preview::entry_icons::link_badge;
use bennu_theme::entry_badges::EntryBadge;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use file_core::DirectoryEntry;
use thumbnails::ThumbnailRequest;
use tondo_ui::{
    column, come_and_go, container, fill, hover_caption, image, layers, paragraph, row, space,
    swap, wall, Align, Corner, Edges, Element, Fit, Length, List, TextBlock, TextSize, Tone,
};

use super::entry_items::{grouped_with_rail, of_entries, pane_shown};
use super::entry_line::with_marks;
use super::files::{
    peeking_icon, placeholder_icon, renamable, status_line, tag_dots, with_transfer,
};
use super::shown_item::{shown_item, ShownEntry, ShownItem};
use super::{entry_marks, MainShell};
use crate::app::photo_shapes::{wall_icon_side, wall_photo_edge};
use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, Message};

/// 名字最多写几行：竖着的照片窄，一行写不下几个字。
const NAME_LINES: NonZeroUsize = NonZeroUsize::new(2).expect("不是零");
/// 卡片里图标和名字隔多远、字离边多远（逻辑像素）。
const NAME_GAP: f32 = 8.0;
const CARD_PADDING: f32 = 10.0;
/// 照片角上的标记、底边的名字离边多远。
const INSET: f32 = 6.0;
/// 照片上正写着的一圈进度多大。
const RING: f32 = 48.0;
/// 角标按多大的图标算。
const BADGE_ICON: f32 = 56.0;

/// 一项怎么画：卡片上的图标多大，是不是照片（能做缩略图的文件，坏了的不算），是照片的话名字是不是一直浮着（选中了、开着的菜单
/// 对着它）。设了封面的文件夹还是卡片，封面当图标。
#[derive(PartialEq)]
struct Look {
    icon_side: f32,
    is_photo: bool,
    named: bool,
}

pub(super) fn photo_wall(browser: &FileBrowser, pane: BrowserPaneId) -> List<MainShell> {
    let row_height = browser.user_config().photo_wall_row();
    let (icon_side, photo_edge) = (wall_icon_side(row_height), wall_photo_edge(row_height));
    let items = browser.list_items(pane);
    let built = Rc::clone(&items);
    let wall = wall(
        row_height,
        browser.wall_shapes(pane),
        move |shell: &MainShell, item| {
            let row = built.row(pane_shown(shell, pane), built.item_row(item));
            let row = row.expect("项都在行流里");
            let is_photo = row.entry().is_some_and(|entry| {
                let photo = ThumbnailRequest::for_entry(entry, photo_edge);
                let photo = photo.filter(|photo| photo.cover_of.is_none());
                photo.is_some_and(|photo| !shell.browser.thumbnail_cache.has_failed(&photo))
            });
            let browser = &shell.browser;
            let chosen = [
                browser.shown_selected_paths(pane),
                &browser.pane_tab(pane).selected_paths,
            ];
            let named = row
                .entry()
                .is_some_and(|entry| chosen.iter().any(|chosen| chosen.contains(entry.path())));
            let shown = ShownItem::of_row(shell, pane, &row, (icon_side, photo_edge));
            let look = Look {
                icon_side,
                is_photo,
                named,
            };
            shown_item(pane, shown, look, wall_item)
        },
    )
    .on_shown_runs(
        move |shell: &mut MainShell, shown: &[Range<usize>], motion| {
            shell.dispatch(Message::GridShown(pane, shown.to_vec(), motion));
        },
    );
    grouped_with_rail(of_entries(wall, browser, pane, &items), &items)
}

fn wall_item(
    shell: &MainShell,
    pane: BrowserPaneId,
    item: &ShownItem,
    look: &Look,
) -> Element<MainShell> {
    match item {
        ShownItem::Entry(shown) => {
            let entry = shown.entry();
            let content = match look.is_photo {
                true => photo(shell, pane, shown, look.named),
                false => entry_card(shell, pane, shown, look.icon_side),
            };
            entry_marks::faded_entry(shell, entry, content)
        }
        ShownItem::Incoming { member, .. } => {
            let part = |part, content| entry_part(pane, &member.target, part, content);
            let icon = placeholder_icon(shell, member, look.icon_side);
            let name = card_name(member.name().to_string_lossy(), Tone::Muted);
            card(
                part(EntryPart::Icon, icon),
                part(EntryPart::Name, name.into()),
            )
        }
        ShownItem::Status(status, _) => container(status_line(*status))
            .center()
            .width(fill())
            .height(fill())
            .into(),
    }
}

/// 一张照片（缩略图还没做好的先是一块淡底），角上叠着标记，名字浮在底边上。
fn photo(
    shell: &MainShell,
    pane: BrowserPaneId,
    shown: &ShownEntry,
    named: bool,
) -> Element<MainShell> {
    let (entry, thumbnail) = (shown.entry(), &shown.thumbnail);
    let picture = match thumbnail {
        Some(thumbnail) => {
            let picture = image(thumbnail.clone())
                .fit(Fit::Cover)
                .corner(Corner::Inner)
                .width(fill())
                .height(fill());
            // 透着的地方不垫底的话什么都看不见，选中了还会露出整块框的颜色。
            match thumbnail.is_opaque() {
                true => picture.into(),
                false => layers![plate(space(0, 0)), picture]
                    .width(fill())
                    .height(fill())
                    .into(),
            }
        }
        None => plate(space(0, 0)),
    };
    let picture = swap(picture.key(thumbnail.is_some())).crossfading();
    let picture = entry_part(pane, entry.path(), EntryPart::Icon, picture);
    let ring = with_transfer(
        space(RING, RING).into(),
        shell.browser.transfer_ring(entry.path()),
        RING,
    );
    let ring = container(ring).center().width(fill()).height(fill());
    let renaming = shell.browser.renaming.as_deref() == Some(entry.path());
    let (git, dots) = marks(shell, pane, entry);
    let badge =
        |badge: Option<EntryBadge>| badge.map(|badge| shell.pictures.badge(badge, BADGE_ICON));
    let left = git
        .map(on_plate)
        .into_iter()
        .chain(badge(entry_marks::pending_badge(shell, entry)));
    let right = dots
        .map(on_plate)
        .into_iter()
        .chain(badge(link_badge(entry)));
    let photo = layers![picture, ring, corners(left, right)];
    let photo = photo.width(fill()).height(fill());
    let photo = hover_caption(photo, caption(shell, entry)).kept(named || renaming);
    container(photo)
        .named(entry.name().to_string_lossy().into_owned())
        .width(fill())
        .height(fill())
        .into()
}

/// 浮在照片底边上的名字。照片什么颜色都有，垫着菜单那种底才看得清。
fn caption(shell: &MainShell, entry: &DirectoryEntry) -> Element<MainShell> {
    let name = paragraph(entry.name().to_string_lossy())
        .size(TextSize::Caption)
        .max_lines(NAME_LINES)
        .width(Length::Hug)
        .whole_when_cut();
    let name = container(renamable(shell, entry, Align::Start, name))
        .padding(Edges {
            left: 8.0,
            right: 8.0,
            top: 3.0,
            bottom: 3.0,
        })
        .background(Tone::Popover)
        .corner(Corner::Inner);
    container(name).padding(INSET).into()
}

/// 角上的标记：左上 `left`、右上 `right`，淡进来、淡掉。底边留给名字。
fn corners(
    left: impl Iterator<Item = Element<MainShell>>,
    right: impl Iterator<Item = Element<MainShell>>,
) -> Element<MainShell> {
    let line = |marks: Vec<Element<MainShell>>| {
        let marks = (!marks.is_empty()).then(|| row(marks).gap(4.0).align(Align::Center).into());
        come_and_go(marks)
    };
    row![
        line(left.collect()),
        space(fill(), 0),
        line(right.collect())
    ]
    .padding(INSET)
    .width(fill())
    .into()
}

/// 条目的 git 字母、标签圆点。
fn marks(
    shell: &MainShell,
    pane: BrowserPaneId,
    entry: &DirectoryEntry,
) -> (Option<Element<MainShell>>, Option<Element<MainShell>>) {
    let part = |part, content| entry_part(pane, entry.path(), part, content);
    let git = entry_marks::git_mark(shell, entry, TextSize::Body)
        .map(|mark| part(EntryPart::GitMark, mark));
    let dots = tag_dots(shell, entry).map(|dots| part(EntryPart::TagDots, dots));
    (git, dots)
}

/// 照片角上的字、圆点垫一小块底：照片什么颜色都有。
fn on_plate(mark: Element<MainShell>) -> Element<MainShell> {
    container(mark)
        .padding(Edges {
            left: 5.0,
            right: 5.0,
            top: 3.0,
            bottom: 3.0,
        })
        .background(Tone::Popover)
        .corner(Corner::Inner)
        .into()
}

/// 没有图可铺的一项：淡底卡片，图标在上、名字在下。
fn entry_card(
    shell: &MainShell,
    pane: BrowserPaneId,
    shown: &ShownEntry,
    icon_side: f32,
) -> Element<MainShell> {
    let entry = shown.entry();
    let icon = peeking_icon(shell, entry, shown.thumbnail.clone(), icon_side);
    let icon = with_marks(shell, pane, entry, icon, icon_side);
    let name = card_name(entry.name().to_string_lossy(), Tone::Text);
    let name = renamable(shell, entry, Align::Center, name);
    let name = entry_part(pane, entry.path(), EntryPart::Name, name);
    let (git, dots) = marks(shell, pane, entry);
    layers![card(icon, name), corners(git.into_iter(), dots.into_iter())]
        .width(fill())
        .height(fill())
        .into()
}

fn card_name(name: impl Into<String>, tone: Tone) -> TextBlock {
    paragraph(name)
        .max_lines(NAME_LINES)
        .whole_when_cut()
        .align(Align::Center)
        .width(Length::Hug)
        .tone(tone)
}

fn card(icon: Element<MainShell>, name: Element<MainShell>) -> Element<MainShell> {
    plate(column![icon, name].gap(NAME_GAP).align(Align::Center))
}

/// 占满一格的淡底，`content` 在正中。选中的框垫在整格底下：淡底是半透明的，先垫一层不透的。
fn plate(content: impl Into<Element<MainShell>>) -> Element<MainShell> {
    let content = container(content)
        .center()
        .padding(CARD_PADDING)
        .background(Tone::Raised)
        .corner(Corner::Inner)
        .width(fill())
        .height(fill());
    container(content)
        .background(Tone::Card)
        .corner(Corner::Inner)
        .width(fill())
        .height(fill())
        .into()
}

#[cfg(test)]
#[path = "photo_wall_tests.rs"]
mod tests;
