//! 一个选择窗：左边侧栏（顶上写对话框标题，左边的窗口按钮），右边内容区（顶栏、文件区、确认栏）。侧栏和内容区
//! 之间的缝拖宽侧栏；侧栏悬浮时是浮在内容区那一档上的圆角卡片，和主程序同。

use bennu_theme::window_controls::{SidebarStyle, WindowControlSide};
use bennu_ui_types::window;
use tondo::{Transfer, TransferKinds};
use tondo_ui::{
    column, container, drag_window, fill, paragraph, row, space, split, text, Align, Axis, Corner,
    Edges, Element, TextSize, Tone, WindowId,
};

use super::toolbar::{toolbar, window_controls, HEADER_HEIGHT};
use super::{files, footer, sidebar, PortalShell};
use crate::picker_session::{PickerSession, SessionMessage};

/// 侧栏最窄、内容区最窄（逻辑像素）。
const MIN_SIDEBAR: f32 = 140.0;
const MAX_SIDEBAR: f32 = 360.0;
const MIN_CONTENT: f32 = 420.0;
const FLOATING_MARGIN: f32 = 8.0;
const RAIL_INSET: f32 = 10.0;

pub(super) fn picker_window(
    shell: &PortalShell,
    portal: window::Id,
    window: WindowId,
) -> Element<PortalShell> {
    let Some(session) = shell.daemon.windows.get(&portal) else {
        return space(0, 0).into();
    };
    let state = shell.windows.state(window);
    let sheet = container(column![
        toolbar(shell, portal, session, state),
        container(
            super::phone_receive::panel(shell, portal, session)
                .unwrap_or_else(|| files::files(portal, session))
        )
        .width(fill())
        .height(fill()),
        footer::footer(shell, portal, session),
    ])
    .background(Tone::Sheet)
    .width(fill())
    .height(fill());
    let sheet = dropped_files(portal, sheet);
    let (rail, margin) = match shell.daemon.look.sidebar_style {
        SidebarStyle::Embedded => (rail(shell, portal, session, state), 0.0),
        SidebarStyle::Floating => (
            container(
                container(rail(shell, portal, session, state))
                    .background(Tone::Raised)
                    .corner(Corner::Panel)
                    .border(Tone::Outline, 1.0)
                    .width(fill())
                    .height(fill()),
            )
            .padding(FLOATING_MARGIN)
            .background(Tone::Sheet)
            .width(fill())
            .height(fill())
            .into(),
            FLOATING_MARGIN * 2.0,
        ),
    };
    split(Axis::Horizontal, rail, sheet)
        .at(session.sidebar_width() + margin)
        .min(MIN_SIDEBAR + margin, MIN_CONTENT)
        .max(MAX_SIDEBAR + margin)
        .on_resize(move |shell: &mut PortalShell, at| {
            if let Some(session) = shell.daemon.windows.get_mut(&portal) {
                session.set_sidebar_width(at - margin);
            }
        })
        .into()
}

/// 侧栏：顶上一条和顶栏一样高（左边的窗口按钮、对话框标题），下面是位置。
fn rail(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    state: tondo_ui::WindowState,
) -> Element<PortalShell> {
    let mut header = window_controls(shell, WindowControlSide::Left, state);
    header.push(
        text(session.window_title())
            .size(TextSize::Body)
            .tone(Tone::Muted)
            .width(fill())
            .into(),
    );
    let notice = session.sidebar().notice.clone().map(|notice| {
        container(
            container(paragraph(notice).size(TextSize::Caption).tone(Tone::Danger))
                .padding(Edges::symmetric(6.0, 10.0))
                .background(Tone::DangerSoft)
                .corner(Corner::Control)
                .width(fill()),
        )
        .padding(RAIL_INSET)
        .width(fill())
        .into()
    });
    let mut parts: Vec<Element<PortalShell>> = vec![
        drag_window(
            row(header)
                .gap(4.0)
                .align(Align::Center)
                .padding(Edges {
                    left: RAIL_INSET + 2.0,
                    right: RAIL_INSET,
                    ..Edges::ZERO
                })
                .width(fill())
                .height(HEADER_HEIGHT),
        )
        .into(),
        container(sidebar::sidebar(shell, portal, session))
            .padding(Edges {
                left: RAIL_INSET,
                right: RAIL_INSET,
                ..Edges::ZERO
            })
            .width(fill())
            .height(fill())
            .into(),
    ];
    parts.extend(notice);
    tondo_ui::column(parts).into()
}

/// 别的程序拖进来的文件放在窗口里：进到它所在的文件夹选中它（会话的 `ItemsDropped`）。
/// 看是文件夹还是文件要读磁盘，放后台。
fn dropped_files(
    portal: window::Id,
    content: impl Into<Element<PortalShell>>,
) -> Element<PortalShell> {
    let takes = |_: &PortalShell, _| TransferKinds::FILES;
    tondo_ui::drop_area(
        content,
        takes,
        move |shell: &mut PortalShell, dropped, _| {
            let uris = match dropped {
                Ok(Transfer::Files(uris)) => uris,
                Ok(other) => unreachable!("只收文件：{other:?}"),
                Err(failure) => {
                    tracing::warn!(?failure, "拖进来的没收成");
                    return;
                }
            };
            let paths = match desktop_linux::file_clipboard::parse_file_uri_list(&uris.join("\n")) {
                Ok(paths) => paths,
                Err(error) => {
                    tracing::warn!(%error, "拖进来的不是本机文件的地址，不收");
                    return;
                }
            };
            let handle = shell.handle.clone().expect("拖放时框架已经开始跑了");
            shell.executor.spawn_blocking(move || {
                let items = crate::picker_session::paste::existing_items(paths);
                if items.is_empty() {
                    return;
                }
                handle.update(move |shell| {
                    shell.session_message(portal, SessionMessage::ItemsDropped { items });
                });
            });
        },
    )
    .into()
}
