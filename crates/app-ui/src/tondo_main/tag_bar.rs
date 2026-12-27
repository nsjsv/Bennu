//! 看着标签时文件上面的一条：在用的几个标签，中间写着是都要有还是有一个就行，点一下换；再选一个、不要哪个从菜单里挑；最后
//! 「更多筛选」在下面拉出搜索的筛选条。

use std::collections::HashSet;

use bennu_theme::icons::IconSymbol;
use file_core::tag_key;
use file_search::{TagFilter, TagFilters, TagJoin};
use tondo_ui::{
    container, dots, item, menu_button, menu_item, swap, tag, text, tooltip, wrap, Corner, Dot,
    Edges, Element, MenuItem, TextSize, Tone,
};

use super::search_bar::{act, face, searching};
use super::MainShell;
use crate::app::tags::TagMessage;
use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, Message, SearchWorkspaceState};
use crate::tondo_theme::tag_dot;

/// 同名的标签有几种颜色时最多画几个圆点。
const NAMESAKE_DOTS: usize = 3;

pub(super) fn tag_bar(
    shell: &MainShell,
    pane: BrowserPaneId,
    search: &SearchWorkspaceState,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let tags = &search.filters.tags;
    let mut parts: Vec<Element<MainShell>> = Vec::new();
    for (index, wanted) in tags.wanted.iter().enumerate() {
        if index > 0 {
            parts.push(joined_by(pane, tags).key(("并", index)));
        }
        parts.push(used(browser, pane, tags, wanted));
    }
    for (index, unwanted) in tags.unwanted.iter().enumerate() {
        let without = padded(text(tr!("not")).size(TextSize::Caption).tone(Tone::Muted));
        parts.push(without.key(("不要", index)));
        parts.push(used(browser, pane, tags, unwanted));
    }
    if unused(browser, tags).next().is_some() {
        let another = face(shell, Some(IconSymbol::Plus), tr!("Another tag"), false);
        let wanted = |tag| Message::SearchTagToggled(tag);
        let another = menu_button(another, move |shell| choices(shell, pane, wanted));
        parts.push(Element::from(another).key("再选"));
        let excluded = |tag| Message::Tags(TagMessage::TagExcluded(tag));
        let without = face(shell, None, tr!("Without"), false);
        let without = menu_button(without, move |shell| choices(shell, pane, excluded));
        parts.push(Element::from(without).key("排除"));
    }
    let open = search.shows_filters();
    let more = face(shell, None, tr!("More filters"), open);
    let more = item(more).on_press(move |shell: &mut MainShell| {
        let turned = match open {
            true => Message::SearchWorkspaceClosed,
            false => Message::Tags(TagMessage::PageFiltersOpened),
        };
        act(shell, pane, turned);
    });
    parts.push(Element::from(more).key("更多"));
    container(wrap(parts).gap(6.0))
        .padding(Edges::symmetric(6.0, 4.0))
        .into()
}

/// 在用的一个，点 × 不用它了。只剩它一个时没有 ×：看的就是它。
fn used(
    browser: &FileBrowser,
    pane: BrowserPaneId,
    tags: &TagFilters,
    used: &TagFilter,
) -> Element<MainShell> {
    let mut block = tag(used.name.clone());
    if let [dot, ..] = tag_dots(browser, used)[..] {
        block = block.dot(dot);
    }
    if tags.only().is_none() {
        let dropped = used.clone();
        block = block.on_remove(move |shell: &mut MainShell| {
            act(shell, pane, Message::SearchTagToggled(dropped.clone()));
        });
    }
    Element::from(block).key((tag_key(&used.name), used.color))
}

/// 两个要有的中间那个字：「且」点了变「或」，再点变回来。
fn joined_by(pane: BrowserPaneId, tags: &TagFilters) -> Element<MainShell> {
    let (word, says) = match tags.join {
        TagJoin::All => (
            tr!("and"),
            tr!("All of them are needed. Press to need any."),
        ),
        TagJoin::Any => (tr!("or"), tr!("Any of them is enough. Press to need all.")),
    };
    let word = text(word).size(TextSize::Caption).tone(Tone::AccentInk);
    let turned = item(padded(swap(Element::from(word).key(tags.join))));
    let turned = turned.on_press(move |shell: &mut MainShell| {
        act(shell, pane, Message::Tags(TagMessage::TagJoinTurned));
    });
    tooltip(turned, says).into()
}

fn padded(content: impl Into<Element<MainShell>>) -> Element<MainShell> {
    container(content)
        .padding(Edges::symmetric(5.0, 8.0))
        .corner(Corner::Control)
        .into()
}

/// 还没用上的标签，一个名字一行：同名的几种颜色都算。
fn unused<'a>(
    browser: &'a FileBrowser,
    tags: &'a TagFilters,
) -> impl Iterator<Item = &'a file_core::Tag> {
    let mut listed = HashSet::new();
    browser.all_tags.iter().filter(move |tag| {
        let name = tag.name.as_str();
        !tags.uses(&any_color(name)) && listed.insert(tag_key(name))
    })
}

fn any_color(name: &str) -> TagFilter {
    TagFilter {
        name: name.to_owned(),
        color: None,
    }
}

fn choices(
    shell: &MainShell,
    pane: BrowserPaneId,
    chosen: fn(TagFilter) -> Message,
) -> Vec<MenuItem<MainShell>> {
    let choices = unused(&shell.browser, &searching(shell, pane).filters.tags);
    let choices = choices.map(|tag| {
        let filter = any_color(tag.name.as_str());
        menu_item(tag.name.as_str())
            .dot(tag_dot(tag.color))
            .on_press(move |shell: &mut MainShell| act(shell, pane, chosen(filter.clone())))
    });
    choices.collect()
}

/// 叫 `filter` 这个名字的标签的颜色；只因为有下层才有的上层没有自己的。
pub(super) fn tag_dots(browser: &FileBrowser, filter: &TagFilter) -> Vec<Dot> {
    let key = tag_key(&filter.name);
    let named = browser
        .all_tags
        .iter()
        .filter(|tag| filter.color.is_none_or(|color| color == tag.color) && tag.name.key() == key);
    let colors = named.take(NAMESAKE_DOTS).map(|tag| tag_dot(tag.color));
    colors.collect()
}

/// `filter` 的圆点；没有自己的颜色时是标签图标。
pub(super) fn tag_mark(shell: &MainShell, filter: &TagFilter, size: f32) -> Element<MainShell> {
    let colors = tag_dots(&shell.browser, filter);
    match colors.is_empty() {
        true => tondo_ui::icon(shell.pictures.symbol(IconSymbol::Tag))
            .size(size)
            .into(),
        false => dots(colors).into(),
    }
}
