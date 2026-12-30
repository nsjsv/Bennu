//! 内容区顶上一条：后退、前进、上一级，地址栏（一段段的路径，点空白处改成输入框），新建文件夹，搜索框，视图切换，
//! 窗口按钮；拖空白处挪窗口。

use bennu_localization::tr;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use bennu_theme::address_bar::{breadcrumb_segments, BreadcrumbSegment, BreadcrumbSegmentKind};
use bennu_theme::icons::IconSymbol;
use bennu_theme::window_controls::{WindowControlKind, WindowControlSide};
use bennu_ui_types::window;
use tondo_ui::{
    container, drag_window, fill, gestures, icon, icon_button, item, row, scroll_across, squeeze,
    suggestions, swap, text, text_input, tooltip, window_button, with_pointer, Align, Corner,
    Edges, Element, PointerShape, Tone, WindowButton, WindowState,
};

use super::PortalShell;
use crate::picker_session::{
    PickerLocation, PickerSession, PickerViewMode, SearchSpec, SessionMessage,
};
use crate::task::PortalField;

pub(super) const HEADER_HEIGHT: f32 = 54.0;
const ADDRESS_HEIGHT: f32 = 32.0;
const SEARCH_WIDTH: f32 = 180.0;
/// 搜着的时候搜索框宽一点，看得见打了什么。
const SEARCHING_WIDTH: f32 = 240.0;
const INSET: f32 = 12.0;
/// 有名字的路径段最窄缩到多宽（和主窗口一样）。
const CRUMB_FLOOR: f32 = 58.0;
const CRUMB_PADDING: Edges = Edges::symmetric(6.0, 8.0);

pub(super) fn toolbar(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    state: WindowState,
) -> Element<PortalShell> {
    let send = move |message: SessionMessage| {
        move |shell: &mut PortalShell| shell.session_message(portal, message.clone())
    };
    let symbol = |symbol| shell.pictures.symbol(symbol);
    let mut back = icon_button(symbol(IconSymbol::ArrowLeft));
    if session.can_navigate_back() {
        back = back.on_press(send(SessionMessage::NavigateBack));
    }
    let mut forward = icon_button(symbol(IconSymbol::ArrowRight));
    if session.can_navigate_forward() {
        forward = forward.on_press(send(SessionMessage::NavigateForward));
    }
    let up = icon_button(symbol(IconSymbol::ArrowUp)).on_press(send(SessionMessage::NavigateUp));
    let mut items: Vec<Element<PortalShell>> = vec![
        tooltip(back, tr!("Back")).into(),
        tooltip(forward, tr!("Forward")).into(),
        tooltip(up, tr!("Up Folder")).into(),
        address(shell, portal, session),
    ];
    if session.offers_new_folder() {
        items.push(super::editing::new_folder_button(shell, portal, session));
    }
    items.push(search(shell, portal, session));
    for (mode, glyph, name) in [
        (
            PickerViewMode::Columns,
            IconSymbol::Columns,
            tr!("Columns View"),
        ),
        (PickerViewMode::List, IconSymbol::List, tr!("List View")),
        (PickerViewMode::Icons, IconSymbol::Grid, tr!("Icons View")),
    ] {
        let chosen = icon_button(symbol(glyph))
            .toggled(session.chosen_view_mode() == mode)
            .on_press(send(SessionMessage::ViewModeSelected { mode }));
        items.push(tooltip(chosen, name).into());
    }
    items.extend(window_controls(shell, WindowControlSide::Right, state));
    drag_window(
        row(items)
            .gap(6.0)
            .align(Align::Center)
            .padding(Edges {
                left: INSET,
                right: INSET,
                ..Edges::ZERO
            })
            .width(fill())
            .height(HEADER_HEIGHT),
    )
    .into()
}

/// 地址栏：一段段的路径，点哪段去哪；点空白处（或 Ctrl+L）改成输入框，打路径回车去。打的时候下面列出能补全的
/// 路径：上下键挑、Tab 补上，点一条直接去。回收站、侧栏点开的标签和智能文件夹没有路径段，写它的名字。
fn address(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Element<PortalShell> {
    let request_path = session.request_path().to_owned();
    if let Some(editing) = session.address_editing() {
        let focus = shell.field_focus(&request_path, PortalField::Address, &editing.draft);
        let mut field = text_input(editing.draft.as_str())
            .placeholder(tr!("Go to a path; ~ is your home folder"))
            .select_all_requests(focus.select_all_requests)
            .on_change(move |shell: &mut PortalShell, draft| {
                shell.session_message(portal, SessionMessage::AddressEditChanged(draft));
            })
            .on_submit(move |shell: &mut PortalShell| {
                shell.session_message(portal, SessionMessage::AddressEditingSubmitted);
            })
            .on_cancel(move |shell: &mut PortalShell| {
                shell.session_message(portal, SessionMessage::AddressEditingCancelled);
            })
            // 点到别处是不改了：门户问一下地址框还有没有焦点再收起。
            .on_focus(move |shell: &mut PortalShell, focused| {
                shell.field_focused(&request_path, PortalField::Address, focused);
                if !focused {
                    shell.dispatch(crate::Message::AddressInputFocusChecked {
                        window: portal,
                        is_focused: false,
                    });
                }
            })
            .width(fill());
        if let Some(range) = focus.select {
            field = field.focused(true).select_on_focus(range);
        }
        let rows = editing
            .suggestions
            .iter()
            .map(|path| path.to_string_lossy().into_owned());
        // 点的是画出来的那份；建议在这之间换了的话门户认不出它，不去。
        let shown = editing.suggestions.clone();
        return suggestions(swap(Element::from(field).key(true)), rows)
            .chosen(editing.suggestion_selection)
            .on_pick(move |shell: &mut PortalShell, row| {
                let path = shown[row].clone();
                shell.session_message(portal, SessionMessage::AddressSuggestionSelected { path });
            })
            .into();
    }
    // 改完、不改了：输入框盖在路径上淡掉。
    let path = address_path(shell, portal, session);
    suggestions(swap(path.key(false)), Vec::<String>::new()).into()
}

/// 地址栏平时的样子：一段段的路径，没有路径的写名字。点空白处改成输入框。
fn address_path(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Element<PortalShell> {
    let place = match session.breadcrumb_directory() {
        Some(directory) => breadcrumbs(shell, portal, session, directory),
        None => {
            let title = match session.location() {
                PickerLocation::Search(SearchSpec::Tag(tag)) => tag.name.clone(),
                PickerLocation::Search(SearchSpec::SmartFolder(query)) => query.clone(),
                PickerLocation::Trash => tr!("Trash"),
                PickerLocation::Directory(_) | PickerLocation::Search(_) => String::new(),
            };
            container(text(title).elide_middle())
                .padding(CRUMB_PADDING)
                .into()
        }
    };
    let place = container(place)
        .width(fill())
        .height(ADDRESS_HEIGHT)
        .align_y(Align::Center);
    let place = gestures(place).on_press(move |shell: &mut PortalShell, _, _| {
        shell.session_message(portal, SessionMessage::AddressEditingStarted);
    });
    // 点空白处是去改字，指针和输入框里一样。
    with_pointer(PointerShape::Text, place).into()
}

fn breadcrumbs(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    directory: &Path,
) -> Element<PortalShell> {
    let chevron = || {
        icon(shell.pictures.symbol(IconSymbol::ChevronRight))
            .size(14.0)
            .tone(Tone::Faint)
    };
    // 放不下时有名字的段按各自能缩的同比例缩，名字从中间省掉，最窄缩到 `CRUMB_FLOOR`；缩到底还放不下
    // 就横着滚（滚轮上下转也是），换了文件夹滑到最右，露出现在在的那一段。主目录画成小房子，不缩。
    let crumb = |segment: BreadcrumbSegment| -> Element<PortalShell> {
        let label: Element<PortalShell> = match &segment.kind {
            BreadcrumbSegmentKind::Home => icon(shell.pictures.symbol(IconSymbol::House))
                .size(16.0)
                .into(),
            BreadcrumbSegmentKind::Root | BreadcrumbSegmentKind::Name(_) => {
                text(segment.display_text()).elide_middle().into()
            }
        };
        let label = container(label)
            .padding(CRUMB_PADDING)
            .corner(Corner::Control);
        let target = segment.target;
        item(label)
            .on_press(move |shell: &mut PortalShell| {
                shell.session_message(
                    portal,
                    SessionMessage::BreadcrumbActivated {
                        target: target.clone(),
                    },
                );
            })
            .into()
    };
    let mut parts: Vec<Element<PortalShell>> = Vec::new();
    let mut floors = Vec::new();
    for segment in breadcrumb_segments(directory, session.home_dir()) {
        if !parts.is_empty() {
            parts.push(chevron().into());
            floors.push(None);
        }
        match segment.kind {
            // 只有一个小房子，没有字：提示也是读屏软件念的名字。
            BreadcrumbSegmentKind::Home => {
                floors.push(None);
                parts.push(tooltip(crumb(segment), tr!("Home")).into());
            }
            BreadcrumbSegmentKind::Root | BreadcrumbSegmentKind::Name(_) => {
                floors.push(Some(CRUMB_FLOOR));
                parts.push(crumb(segment));
            }
        }
    }
    let mut key = DefaultHasher::new();
    directory.hash(&mut key);
    scroll_across(squeeze(parts, floors).gap(2.0))
        .end_on(key.finish())
        .into()
}

fn search(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Element<PortalShell> {
    let request_path = session.request_path().to_owned();
    let input = session.search_input();
    let searching = session.location().search().is_some() || !input.is_empty();
    let focus = shell.field_focus(&request_path, PortalField::Search, input);
    let mut field = text_input(input)
        .icon(shell.pictures.symbol(IconSymbol::Search))
        .placeholder(tr!("Search"))
        .focused(focus.focused)
        .select_all_requests(focus.select_all_requests)
        .on_focus(move |shell: &mut PortalShell, focused| {
            shell.field_focused(&request_path, PortalField::Search, focused);
        })
        .on_change(move |shell: &mut PortalShell, value| {
            shell.session_message(portal, SessionMessage::SearchInputChanged(value));
        })
        .on_submit(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::SearchSubmitted);
        })
        .on_cancel(move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::SearchCleared);
        })
        .width(if searching {
            SEARCHING_WIDTH
        } else {
            SEARCH_WIDTH
        });
    if let Some(range) = focus.select {
        field = field.select_on_focus(range);
    }
    field.into()
}

/// 用户放在 `side` 这边的窗口按钮（主程序设置里能挪、能藏）。
pub(super) fn window_controls(
    shell: &PortalShell,
    side: WindowControlSide,
    state: WindowState,
) -> Vec<Element<PortalShell>> {
    shell
        .daemon
        .look
        .window_controls
        .placements_on(side)
        .filter(|placement| placement.visibility().is_visible())
        .map(|placement| {
            let kind = placement.kind();
            let button = match kind {
                WindowControlKind::Minimize => WindowButton::Minimize,
                WindowControlKind::MaximizeRestore if state.maximized => WindowButton::Restore,
                WindowControlKind::MaximizeRestore => WindowButton::Maximize,
                WindowControlKind::Close => WindowButton::Close,
            };
            tooltip(window_button(button), kind.label()).into()
        })
        .collect()
}
