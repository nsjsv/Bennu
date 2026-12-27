//! 「所有标签」一页旁边那一列：全部标签，勾没勾选的都列，点一个，右边就是带着它的东西。右键、拖动、就地打名字和侧栏的那一组
//! 一样。

use std::iter;

use bennu_sidebar::SidebarSection;
use tondo_ui::{container, fill, nav, scroll, Edges, Element};

use super::super::view::RAIL_INSET;
use super::super::MainShell;
use super::tags::{can_nest, nest, new_tag, place_of, send, tag_menu, TagRows};
use super::{arrangement, takes, Entry, Place};
use crate::app::tags::{TagMessage, TagSurface};
use crate::model::{BrowserPaneId, Message, SearchWorkspaceState};

/// 这一列多宽（逻辑像素）。
pub(in crate::tondo_main) const WIDTH: f32 = 208.0;

pub(in crate::tondo_main) fn tag_column(
    shell: &MainShell,
    pane: BrowserPaneId,
    search: &SearchWorkspaceState,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let tags = &search.filters.tags;
    let rows = TagRows {
        shell,
        surface: TagSurface::Page,
        width: WIDTH - 2.0 * RAIL_INSET,
        searched: Some(tags),
    };
    let column = nav(place_of(browser, tags))
        .section(tr!("Tags"), iter::empty::<Entry>())
        .section_action(new_tag(shell, TagSurface::Page))
        .nests(can_nest, nest);
    let column = rows
        .add_to(column, browser.tag_tree.rows().iter())
        .on_arrange(|shell: &mut MainShell, _, places| {
            let arranged = arrangement(SidebarSection::Tags, places);
            shell.dispatch(Message::SidebarArranged(arranged));
        })
        .on_select(move |shell: &mut MainShell, place| {
            shell.dispatch(Message::PaneFocused(pane));
            send(shell, TagMessage::PageTagPicked(tag(place)));
        })
        .on_middle_press(move |shell: &mut MainShell, place| {
            shell.dispatch(Message::PaneFocused(pane));
            send(shell, TagMessage::SidebarTagOpenedInNewTab(tag(place)));
        })
        .menu(|shell: &MainShell, place| tag_menu(shell, &tag(place.clone()), TagSurface::Page))
        .drop_into(takes, super::dropped)
        .width(fill());
    // 标签多时上下滚，和侧栏一样。
    container(scroll(column).hiding_bar(RAIL_INSET))
        .padding(Edges {
            left: RAIL_INSET,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill())
        .into()
}

fn tag(place: Option<Place>) -> file_search::TagFilter {
    match place {
        Some(Place::Tag { filter, .. }) => filter,
        _ => unreachable!("这一列里都是标签"),
    }
}
