//! 分栏视图：左边是现在这个文件夹，每点开一个文件夹右边多一栏，一页三栏，再多时横着滚，焦点栏和它右边开着的那一栏
//! 滑到看得见。每栏是一个列表：点、Ctrl 点、Shift 点、框选、上下键由它认，认完交给会话（`ColumnEntriesChosen`）；
//! 左右键、回车照门户的键盘路由。

use std::path::PathBuf;

use bennu_theme::icons::IconSymbol;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use bennu_ui_types::window;
use file_core::entry::FileKind;
use tondo_ui::{
    container, fill, icon, list, row, space, strip, swap, text, Align, Edges, Element, Selection,
    Tone,
};

use super::files::entry_icon;
use super::PortalShell;
use crate::picker_session::VISIBLE_LANE_COUNT;
use crate::picker_session::{PickerSession, SessionMessage};

const ROW_HEIGHT: f32 = 28.0;
const ICON: f32 = 20.0;
const NAME_GAP: f32 = 8.0;
const CHEVRON: f32 = 14.0;
const INSET: f32 = 6.0;
const LANE_INSET: f32 = 8.0;

pub(super) fn columns(
    portal: window::Id,
    session: &PickerSession,
    under: f32,
) -> Element<PortalShell> {
    let chain = session.columns_chain();
    let lanes = (0..chain.len())
        // 点了别的文件夹，这一栏换成它的：旧的留在原处淡掉。
        .map(|lane| swap(lane_view(portal, session, lane).key(&chain[lane])).into())
        .collect();
    let shares = vec![1.0 / VISIBLE_LANE_COUNT as f32; chain.len()];
    strip(lanes, VISIBLE_LANE_COUNT, shares)
        .reveal(session.columns_focused()..chain.len())
        .slides_under(under)
        .into()
}

/// 第 `lane` 栏的条目（照会话现在的那一份）。
fn lane_entries(session: &PickerSession, lane: usize) -> Vec<PathBuf> {
    session
        .column_entries_iter(lane)
        .map(|entry| entry.path().to_path_buf())
        .collect()
}

/// 这一栏里选中的；没选这一栏里的东西时，右边开着的那个文件夹亮着（没有键盘光标）。
fn lane_selection(session: &PickerSession, lane: usize) -> Selection {
    let entries = lane_entries(session, lane);
    let position = |path: &std::path::Path| entries.iter().position(|each| each == path);
    let highlighted: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, path)| session.columns_entry_highlighted(lane, path))
        .map(|(index, _)| index)
        .collect();
    if highlighted.is_empty() {
        let opened = session
            .columns_chain()
            .get(lane + 1)
            .and_then(|opened| position(opened))
            .map(|index| index..index + 1);
        return Selection::new(opened.into_iter().collect(), None, None);
    }
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for index in highlighted {
        match ranges.last_mut() {
            Some(last) if last.end == index => last.end = index + 1,
            _ => ranges.push(index..index + 1),
        }
    }
    let cursor = (lane == session.columns_focused())
        .then(|| session.cursor_path().and_then(position))
        .flatten();
    Selection::new(ranges, cursor, cursor)
}

/// 右键菜单对着、又没选中的那一行。右边开着的那个文件夹本来就亮着，不另围。
fn lane_menu_ring(session: &PickerSession, lane: usize) -> Selection {
    session
        .unselected_menu_target(Some(lane))
        .filter(|target| {
            session.columns_chain().get(lane + 1).map(PathBuf::as_path) != Some(*target)
        })
        .and_then(|target| {
            session
                .column_entries_iter(lane)
                .position(|entry| entry.path() == target)
        })
        .map_or_else(Selection::default, Selection::only)
}

fn lane_view(portal: window::Id, session: &PickerSession, lane: usize) -> Element<PortalShell> {
    let count = session.column_entry_count(lane);
    if count == 0 {
        // 读完了才说空；还在读时什么都不写。
        let message = match session.column_listed(lane) {
            true => session.empty_message(),
            false => String::new(),
        };
        return container(text(message).tone(Tone::Muted))
            .padding(16)
            .width(fill())
            .height(fill())
            .into();
    }
    let lane_list = list(count, ROW_HEIGHT, move |shell: &PortalShell, index| {
        lane_row(shell, portal, lane, index)
    })
    .striped()
    .selection(lane_selection(session, lane))
    // 几栏并排，上下键只归焦点栏；点进另一栏时焦点跟着选中过去（`ColumnEntriesChosen` 换焦点栏）。
    .focused(lane == session.columns_focused())
    .on_focus(move |shell: &mut PortalShell, focused| {
        if focused {
            lane_focused(shell, portal, lane);
        }
    })
    .on_select(picked(portal, lane, move |paths, cursor| {
        SessionMessage::ColumnEntriesChosen {
            lane,
            paths,
            cursor,
        }
    }))
    .menu_on(lane_menu_ring(session, lane))
    .on_menu_target(picked(portal, lane, move |paths, _| {
        SessionMessage::MenuTargeted {
            lane: Some(lane),
            paths,
        }
    }))
    .on_activate(move |shell: &mut PortalShell, index| {
        let Some(path) = shell
            .daemon
            .windows
            .get(&portal)
            .and_then(|session| lane_entries(session, lane).get(index).cloned())
        else {
            return;
        };
        shell.session_message(
            portal,
            SessionMessage::ColumnEntryDoubleClicked { lane, path },
        );
    })
    .on_shown(move |shell: &mut PortalShell, shown, motion| {
        shell.session_message(
            portal,
            SessionMessage::EntriesShown {
                lane: Some(lane),
                shown,
                motion,
            },
        );
    });
    let lane_list = super::editing::with_file_menu(portal, lane_list);
    // 条纹、选中的底不贴着栏间的线。
    let lane_list = container(lane_list)
        .padding(Edges {
            left: LANE_INSET,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill());
    lane_list.into()
}

/// 这一栏的列表认完的那几行换成路径（和刚点的那一个），包进 `message` 交给会话。
fn picked(
    portal: window::Id,
    lane: usize,
    message: impl Fn(Vec<PathBuf>, Option<PathBuf>) -> SessionMessage + 'static,
) -> impl Fn(&mut PortalShell, Selection) + 'static {
    move |shell: &mut PortalShell, selection: Selection| {
        let Some(session) = shell.daemon.windows.get(&portal) else {
            return;
        };
        let entries = lane_entries(session, lane);
        let paths = selection
            .iter()
            .filter_map(|index| entries.get(index).cloned())
            .collect();
        let cursor = selection
            .cursor()
            .and_then(|index| entries.get(index).cloned());
        shell.session_message(portal, message(paths, cursor));
    }
}

/// 点进了另一栏、选中却没变（点的是它右边开着的那个文件夹）：照点了那个文件夹办，焦点移过来、选中它。
fn lane_focused(shell: &mut PortalShell, portal: window::Id, lane: usize) {
    let Some(session) = shell.daemon.windows.get(&portal) else {
        return;
    };
    if session.columns_focused() == lane {
        return;
    }
    let opened = session.columns_chain().get(lane + 1).cloned();
    shell.session_message(
        portal,
        SessionMessage::ColumnEntriesChosen {
            lane,
            paths: opened.iter().cloned().collect(),
            cursor: opened,
        },
    );
}

/// 一行：图标、名字，文件夹后面一个小箭头。选不了的字淡下去。
fn lane_row(
    shell: &PortalShell,
    portal: window::Id,
    lane: usize,
    index: usize,
) -> Element<PortalShell> {
    let Some(entry) = shell.daemon.windows.get(&portal).and_then(|session| {
        session
            .column_entries_iter(lane)
            .nth(index)
            .map(|entry| (session, entry))
    }) else {
        return space(0, 0).into();
    };
    let (session, entry) = entry;
    let tone = match session.entry_dimmed(entry) {
        true => Tone::Faint,
        false => Tone::Text,
    };
    let part = |part, content| entry_part((), entry.path(), part, content);
    let name = super::editing::entry_name(shell, portal, session, entry, tone);
    let mut parts = vec![
        part(EntryPart::Icon, entry_icon(shell, session, entry, ICON)),
        space(NAME_GAP, 0).into(),
        container(part(EntryPart::Name, name)).width(fill()).into(),
    ];
    let dots = shell.pictures.tag_dots(entry, shell.dark());
    parts.extend(dots.map(|dots| part(EntryPart::TagDots, dots)));
    if entry.followed_kind() == FileKind::Directory {
        let chevron = icon(shell.pictures.symbol(IconSymbol::ChevronRight))
            .size(CHEVRON)
            .tone(Tone::Faint);
        parts.push(part(EntryPart::Chevron, chevron.into()));
    }
    row(parts)
        .align(Align::Center)
        .padding(Edges {
            left: INSET,
            right: INSET,
            ..Edges::ZERO
        })
        .width(fill())
        .into()
}
