//! Tondo 画的主窗口：侧栏、工具栏、文件区、状态行。侧栏两种样子：嵌入的是窗口底那一档、贴着窗口左边
//! 从顶到底，和亮一档的内容区之间不画线；悬浮的是浮在内容区那一档上的圆角卡片，四周留空。

use bennu_theme::window_controls::{SidebarStyle, WindowControlSide};
use tondo_ui::{
    column, container, drag_window, fill, row, space, text, toast, Align, Corner, Edges, Element,
    TextSize, Tone,
};

use super::toolbar::{self, settings_button, window_controls, HEADER_HEIGHT};
use super::{dialogs, files, sidebar, tabs, MainShell};
use crate::formatting::{format_middle_ellipsized_text, item_count_label};
use crate::model::Message;

/// 悬浮侧栏离窗口边多远（逻辑像素）。
const FLOATING_MARGIN: f32 = 8.0;
/// 侧栏里的项离侧栏两边多远：选中那块不贴着边。
const RAIL_INSET: f32 = 10.0;
const CONTENT_INSET: f32 = 8.0;
const STATUS_HEIGHT: f32 = 30.0;
const STATUS_INSET: f32 = 20.0;
/// 出错提示最多这么多字，长了从中间省略。
const ERROR_MAX_CHARS: usize = 96;

pub(super) fn main_window(shell: &MainShell) -> Element<MainShell> {
    // 对话框、出错的提示不占地方，盖在上面。
    column![dialogs::dialogs(shell), error_notice(shell), body(shell)].into()
}

fn body(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    if !browser.sidebar_visible() {
        let mut start = window_controls(shell, WindowControlSide::Left);
        start.push(settings_button(shell));
        let sheet = sheet(
            shell,
            start,
            window_controls(shell, WindowControlSide::Right),
        );
        return container(sheet)
            .background(Tone::Card)
            .width(fill())
            .height(fill())
            .into();
    }
    let sheet = sheet(
        shell,
        Vec::new(),
        window_controls(shell, WindowControlSide::Right),
    );
    let width = browser.sidebar_layout_width();
    match browser.user_config().sidebar_style {
        SidebarStyle::Embedded => row![
            container(rail(shell)).width(width).height(fill()),
            container(sheet)
                .background(Tone::Card)
                .width(fill())
                .height(fill()),
        ]
        .into(),
        SidebarStyle::Floating => {
            let card = container(rail(shell))
                .background(Tone::Raised)
                .corner(Corner::Panel)
                .border(Tone::Outline, 1.0)
                .width(width)
                .height(fill());
            container(row![
                container(card)
                    .padding(FLOATING_MARGIN)
                    .width(width + FLOATING_MARGIN)
                    .height(fill()),
                sheet,
            ])
            .background(Tone::Card)
            .width(fill())
            .height(fill())
            .into()
        }
    }
}

/// 侧栏：顶上一条和工具栏一样高（左边的窗口按钮、设置），下面是位置。
fn rail(shell: &MainShell) -> Element<MainShell> {
    let mut header = window_controls(shell, WindowControlSide::Left);
    header.push(space(fill(), 0).into());
    header.push(settings_button(shell));
    column![
        drag_window(
            tondo_ui::row(header)
                .gap(4.0)
                .align(Align::Center)
                .padding(Edges {
                    left: RAIL_INSET + 2.0,
                    right: RAIL_INSET,
                    ..Edges::ZERO
                })
                .width(fill())
                .height(HEADER_HEIGHT),
        ),
        container(sidebar::sidebar(shell))
            .padding(Edges {
                left: RAIL_INSET,
                right: RAIL_INSET,
                ..Edges::ZERO
            })
            .width(fill())
            .height(fill()),
    ]
    .width(fill())
    .height(fill())
    .into()
}

/// 内容区：工具栏、文件、状态行。
fn sheet(
    shell: &MainShell,
    start: Vec<Element<MainShell>>,
    end: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let mut parts = vec![toolbar::toolbar(shell, start, end)];
    parts.extend(tabs::tab_strip(shell));
    parts.push(
        container(files::files(shell))
            .padding(Edges {
                left: CONTENT_INSET,
                right: CONTENT_INSET,
                ..Edges::ZERO
            })
            .width(fill())
            .height(fill())
            .into(),
    );
    parts.push(status(shell));
    tondo_ui::column(parts).width(fill()).height(fill()).into()
}

/// 底下一行小字：有几项，选中了几个。
fn status(shell: &MainShell) -> Element<MainShell> {
    let tab = shell.browser.tab();
    let selected = tab.selected_paths.len();
    let summary = match selected {
        0 => item_count_label(tab.entries.len()),
        _ => format!(
            "{} · {}",
            item_count_label(tab.entries.len()),
            tr!("%1 selected", selected)
        ),
    };
    row![text(summary).size(TextSize::Caption).tone(Tone::Muted)]
        .align(Align::Center)
        .padding(Edges {
            left: STATUS_INSET,
            right: STATUS_INSET,
            ..Edges::ZERO
        })
        .width(fill())
        .height(STATUS_HEIGHT)
        .into()
}

/// 出错时窗口底下浮出来的一句：状态机定多久收起（指针停在上面不收），点「关闭」马上收。收起时还要往下落一会儿，
/// 落的时候照样写着原来那句。
fn error_notice(shell: &MainShell) -> Element<MainShell> {
    let mut last = shell.last_error.borrow_mut();
    let Some((error, generation)) = shell.browser.current_error_notification() else {
        return toast(last.clone(), false).into();
    };
    *last = format_middle_ellipsized_text(error, ERROR_MAX_CHARS);
    toast(last.clone(), true)
        .action(tr!("Close"), move |shell: &mut MainShell| {
            shell.dispatch(Message::GlobalErrorNotificationDismissed(generation));
        })
        .into()
}
