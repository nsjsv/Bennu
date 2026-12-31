//! 分栏视图：左边是现在这个文件夹，每点开一个文件夹右边多一栏，一页三栏，再多时横着滚，焦点栏和它右边开着的那一栏
//! 滑到看得见。每栏是一个列表：点、Ctrl 点、Shift 点、框选、上下键由它认，认完交给会话（`ColumnEntriesChosen`）；
//! 左右键、回车照门户的键盘路由。

use bennu_localization::tr;
use bennu_theme::icons::IconSymbol;
use bennu_tondo::entry_looks::MARK_GAP;
use bennu_tondo::entry_parts::{entry_part, EntryPart};
use bennu_ui_types::window;
use file_core::entry::FileKind;
use tondo_ui::{
    awaiting, column, container, fill, icon, list, paragraph, row, space, strip, swap, Align,
    Edges, Element, Selection, Tone,
};

use super::files::{entry_icon, entry_thumbnail, WAITING_DELAY};
use super::PortalShell;
use crate::picker_session::VISIBLE_LANE_COUNT;
use crate::picker_session::{DirectoryListing, PickerSession, SessionMessage};

const ROW_HEIGHT: f32 = 28.0;
const ICON: f32 = 20.0;
const NAME_GAP: f32 = 8.0;
const CHEVRON: f32 = 14.0;
const INSET: f32 = 6.0;
const LANE_INSET: f32 = 8.0;

pub(super) fn columns(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    under: f32,
) -> Element<PortalShell> {
    let chain = session.columns_chain();
    let lanes = (0..chain.len())
        // 点了别的文件夹，这一栏换成它的：旧的留在原处淡掉。还没读到的先留着旧的，不空一下。
        .map(|lane| match session.column_source(lane) {
            DirectoryListing::Pending => {
                awaiting(lane_note([tr!("Reading the folder...")]), WAITING_DELAY).into()
            }
            DirectoryListing::Failed(details) => {
                let failed = tr!("Could not open this folder");
                swap(lane_note([failed, details.clone()]).key(&chain[lane])).into()
            }
            DirectoryListing::Ready(_) => {
                swap(lane_view(shell, portal, session, lane).key(&chain[lane])).into()
            }
        })
        .collect();
    let shares = vec![1.0 / VISIBLE_LANE_COUNT as f32; chain.len()];
    strip(lanes, VISIBLE_LANE_COUNT, shares)
        .reveal(session.columns_focused()..chain.len())
        .slides_under(under)
        .into()
}

/// 右键菜单对着、又没选中的那一行。右边开着的那个文件夹本来就亮着，不另围。
fn lane_menu_ring(session: &PickerSession, lane: usize) -> Selection {
    session
        .unselected_menu_target(Some(lane))
        .filter(|row| !session.lane_chosen(lane).contains(*row))
        .map_or_else(Selection::default, Selection::only)
}

/// 没有条目的栏顶上几行灰字：空的、读不了的、还在读的。
fn lane_note(lines: impl IntoIterator<Item = String>) -> Element<PortalShell> {
    let lines = lines
        .into_iter()
        .map(|line| paragraph(line).tone(Tone::Muted).into())
        .collect();
    container(column(lines).gap(8.0))
        .padding(16)
        .width(fill())
        .height(fill())
        .into()
}

fn lane_view(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    lane: usize,
) -> Element<PortalShell> {
    let count = session.lane_rows(lane).len();
    if count == 0 {
        return lane_note([session.empty_message()]);
    }
    let lane_list = list(count, ROW_HEIGHT, move |shell: &PortalShell, index| {
        lane_row(shell, portal, lane, index)
    })
    .striped()
    .selection(session.lane_chosen(lane))
    // 几栏并排，上下键只归焦点栏；点进另一栏时焦点跟着选中过去（`ColumnEntriesChosen` 换焦点栏）。正在输入框里打字时哪一栏
    // 都不要，不然一打字焦点就被拿走。
    .focused(lane == session.columns_focused() && shell.list_takes_keys(session))
    .on_focus(move |shell: &mut PortalShell, focused| {
        if focused {
            lane_focused(shell, portal, lane);
        }
    })
    .on_select(move |shell: &mut PortalShell, chosen| {
        shell.session_message(portal, SessionMessage::ColumnEntriesChosen { lane, chosen });
    })
    .on_settled(move |shell: &mut PortalShell, how| {
        shell.session_message(portal, SessionMessage::ColumnChoiceSettled { lane, how });
    })
    .menu_on(lane_menu_ring(session, lane))
    .on_menu_target(move |shell: &mut PortalShell, targets| {
        let lane = Some(lane);
        shell.session_message(portal, SessionMessage::MenuTargeted { lane, targets });
    })
    .on_activate(move |shell: &mut PortalShell, index| {
        let Some(path) = shell
            .daemon
            .windows
            .get(&portal)
            .and_then(|session| session.lane_rows(lane).get(index))
            .map(|row| row.entry.path().to_path_buf())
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

/// 焦点进了另一栏、选中却没变（点的是它右边开着的那个文件夹，或者 Tab 走过来的）：焦点栏跟着过来，选中那个文件夹。
fn lane_focused(shell: &mut PortalShell, portal: window::Id, lane: usize) {
    let Some(session) = shell.daemon.windows.get(&portal) else {
        return;
    };
    if session.columns_focused() == lane {
        return;
    }
    let opened = session.lane_chosen(lane).iter().next();
    let chosen = opened.map_or_else(Selection::default, Selection::only);
    shell.session_message(portal, SessionMessage::ColumnEntriesChosen { lane, chosen });
}

/// 一行：图标、名字，文件夹后面一个小箭头。选不了的字淡下去。
fn lane_row(
    shell: &PortalShell,
    portal: window::Id,
    lane: usize,
    index: usize,
) -> Element<PortalShell> {
    let session = shell.daemon.windows.get(&portal);
    let Some((session, entry)) = session.and_then(|session| {
        let shown = session.lane_rows(lane).get(index)?;
        Some((session, &shown.entry))
    }) else {
        return space(0, 0).into();
    };
    let tone = match session.entry_dimmed(entry) {
        true => Tone::Faint,
        false => Tone::Text,
    };
    let part = |part, content| entry_part((), entry.path(), part, content);
    let name = super::editing::entry_name(shell, portal, session, entry, tone, Tone::Muted);
    let thumbnail = entry_thumbnail(shell, session, entry);
    let mut parts = vec![
        part(EntryPart::Icon, entry_icon(shell, entry, thumbnail, ICON)),
        space(NAME_GAP, 0).into(),
        container(part(EntryPart::Name, name)).width(fill()).into(),
    ];
    if let Some(dots) = shell.pictures.tag_dots(entry, shell.dark()) {
        parts.extend([space(MARK_GAP, 0).into(), part(EntryPart::TagDots, dots)]);
    }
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
