//! 一个选择窗：左边侧栏（顶上写对话框标题，左边的窗口按钮），右边内容区（顶栏、文件区、确认栏）。侧栏和内容区
//! 之间的缝拖宽侧栏；侧栏的两种样子（嵌入、悬浮）见 [`bennu_tondo::rail`]。

use bennu_theme::window_controls::WindowControlSide;
use bennu_tondo::rail::{beside_rail, rail_margin};
use bennu_tondo::window_controls::window_controls;
use bennu_ui_types::window;
use tondo::{Transfer, TransferKinds};
use tondo_ui::{
    column, container, drag_window, fill, paragraph, row, scroll, space, swap, text, unfold, Align,
    Corner, Edges, Element, TextSize, Tone, WindowId,
};

use super::preview::HEADER_GAP;
use super::toolbar::{toolbar, HEADER_HEIGHT};
use super::{files, footer, sidebar, PortalShell};
use crate::picker_session::{PickerSession, SessionMessage};

/// 侧栏最窄、内容区最窄（逻辑像素）。
const MIN_SIDEBAR: f32 = 140.0;
const MAX_SIDEBAR: f32 = 360.0;
const MIN_CONTENT: f32 = 420.0;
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
    let style = shell.daemon.look.sidebar_style;
    // 横着滚的内容能从悬浮的侧栏底下滑过去多宽：一直到窗口的边。
    let under = session.sidebar_width() + 2.0 * rail_margin(style);
    // 「从手机接收」盖住文件区，收完淡掉。
    let phone = super::phone_receive::panel(portal, session);
    let receiving = phone.is_some();
    let area = phone.unwrap_or_else(|| files::files(shell, portal, session, under));
    let sheet = column![
        toolbar(shell, portal, session, state),
        swap(area.key(receiving)),
        footer::footer(shell, portal, session),
    ]
    .width(fill())
    .height(fill());
    let sheet = dropped_files(portal, sheet);
    let rail = rail_content(shell, portal, session, state);
    beside_rail(style, rail, sheet)
        .at(session.sidebar_width())
        .min(MIN_SIDEBAR, MIN_CONTENT)
        .max(MAX_SIDEBAR)
        .on_resize(move |shell: &mut PortalShell, width| {
            if let Some(session) = shell.daemon.windows.get_mut(&portal) {
                session.set_sidebar_width(width);
            }
        })
        .into()
}

/// 侧栏里：顶上一条和工具栏一样高（左边的窗口按钮、对话框标题），下面是位置。
fn rail_content(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
    state: tondo_ui::WindowState,
) -> Element<PortalShell> {
    let config = &shell.daemon.look.window_controls;
    let controls = window_controls(config, WindowControlSide::Left, state, HEADER_GAP);
    let mut header: Vec<_> = controls.into_iter().collect();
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
    column![
        drag_window(
            row(header)
                .gap(HEADER_GAP)
                .align(Align::Center)
                .padding(Edges {
                    left: RAIL_INSET + 2.0,
                    right: RAIL_INSET,
                    ..Edges::ZERO
                })
                .width(fill())
                .height(HEADER_HEIGHT),
        ),
        // 位置多、窗口矮时上下滚。
        container(scroll(sidebar::sidebar(shell, portal, session)).hiding_bar(RAIL_INSET))
            .padding(Edges {
                left: RAIL_INSET,
                ..Edges::ZERO
            })
            .width(fill())
            .height(fill()),
        unfold(notice),
    ]
    .into()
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
            let addresses = match dropped {
                Ok(Transfer::Files(addresses)) => addresses,
                Ok(other) => unreachable!("只收文件：{other:?}"),
                Err(failure) => {
                    tracing::warn!(?failure, "拖进来的没收成");
                    return;
                }
            };
            let addresses = addresses.join("\n");
            let paths = match desktop_linux::file_clipboard::parse_file_uri_list(&addresses) {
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
