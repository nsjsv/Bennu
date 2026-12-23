//! Tondo 画的主窗口：侧栏、工具栏、文件区、状态行。侧栏两种样子：嵌入的是窗口底那一档、贴着窗口左边
//! 从顶到底，和亮一档的内容区之间不画线；悬浮的是浮在内容区那一档上的圆角卡片，四周留空。

use std::time::Duration;

use bennu_theme::window_controls::{SidebarStyle, WindowControlSide};
use tondo_ui::{
    column, container, drag_window, fill, gestures, layers, scroll, space, split, swap, toast,
    unfold, Align, Axis, Corner, Edges, Element, Tone, Wheel,
};

use super::search_bar::search_bar;
use super::task_indicator::{task_indicator, INDICATOR_MARGIN};
use super::toolbar::{self, settings_button, window_controls};
use super::toolbar_editing::{self, covered};
use super::trash_notice::trash_notice;
use super::{bottom_bar, dialogs, dock, files, sidebar, super_box, tabs, terminal, MainShell};
use crate::app::toolbar::HEADER_HEIGHT;
use crate::config::{MAX_SIDEBAR_WIDTH, MIN_COLUMN_WIDTH, MIN_SIDEBAR_WIDTH};
use crate::formatting::format_middle_ellipsized_text;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserPaneLayout, BrowserViewMode, Message, ScrollbarRegion,
    SplitAxis, SPLIT_MIN_PANE_SIZE, SPLIT_PORTION_TOTAL,
};

/// 悬浮侧栏离窗口边多远（逻辑像素）。
const FLOATING_MARGIN: f32 = 8.0;
/// 侧栏里的项离侧栏两边多远：选中那块不贴着边。
const RAIL_INSET: f32 = 10.0;
const CONTENT_INSET: f32 = 8.0;
/// 出错提示最多这么多字，长了从中间省略。
const ERROR_MAX_CHARS: usize = 96;
/// 出错提示停多久：一句话来得及读完。
const ERROR_LINGER: Duration = Duration::from_secs(5);

pub(super) fn main_window(shell: &MainShell) -> Element<MainShell> {
    // 停靠栏的视频铺满主窗口：只有视频，按预览窗口那套画（浮动条、四周黑、停住藏光标）。
    if shell.browser.main_window_shows_video_fullscreen() {
        return bennu_preview::tondo_panel::window_preview(shell);
    }
    // 对话框、出错的提示不占地方，盖在上面。
    let window = column![dialogs::dialogs(shell), error_notice(shell), body(shell)];
    // 落点那一层一直在（没有时是空的）：有没有它窗口的树都一样，拖着标签的那一块不被换掉，不丢正抓着的指针。
    let target = split_target(shell).unwrap_or_else(|| space(0, 0).into());
    layers(vec![
        window.into(),
        target,
        toolbar_editing::drag_ghost(shell),
    ])
    .into()
}

/// 拉着标签时，松手会分到的那一边：状态机按窗口里的位置算好，这里压暗、描一圈强调色。
fn split_target(shell: &MainShell) -> Option<Element<MainShell>> {
    let bounds = shell.browser.pulled_tab_landing()?;
    let target = container(space(bounds.width, bounds.height))
        // 透出底下的内容，看得见分到哪。
        .background(Tone::Scrim)
        .border(Tone::Accent, 2.0)
        .corner(Corner::Panel);
    Some(
        container(target)
            .padding(Edges {
                left: bounds.x,
                top: bounds.y,
                ..Edges::ZERO
            })
            .into(),
    )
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
            .background(Tone::Sheet)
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
    // 悬浮的侧栏四周空着：拖的缝在空白外面，报给状态机的是卡片本身多宽。
    let (rail, margin) = match browser.user_config().sidebar_style {
        SidebarStyle::Embedded => (covered(shell, rail(shell), false), 0.0),
        SidebarStyle::Floating => (
            container(
                container(covered(shell, rail(shell), false))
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
    let sheet = container(sheet)
        .background(Tone::Sheet)
        .width(fill())
        .height(fill());
    split(Axis::Horizontal, rail, sheet)
        .at(width + margin)
        .min(MIN_SIDEBAR_WIDTH + margin, MIN_COLUMN_WIDTH)
        .max(MAX_SIDEBAR_WIDTH + margin)
        .on_resize(move |shell: &mut MainShell, at| {
            shell.dispatch(Message::SidebarWidthDragged(at - margin));
        })
        .on_resized(move |shell: &mut MainShell, at| {
            shell.dispatch(Message::SidebarWidthChosen(at - margin));
        })
        .into()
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
        with_task_indicator(
            shell,
            // 侧栏放不下（标签多、设备多）时上下滚。
            container(scroll(sidebar::sidebar(shell)))
                .padding(Edges {
                    left: RAIL_INSET,
                    right: RAIL_INSET,
                    ..Edges::ZERO
                })
                .width(fill())
                .height(fill())
                .into(),
            Align::End,
        ),
    ]
    .width(fill())
    .height(fill())
    .into()
}

/// 有任务时在 `area` 的下面一角压一个任务圆钮：侧栏的右下角（`Align::End`），侧栏藏起来时文件区的左下角
/// （`Align::Start`）。圆钮只占它自己那一块，别处照样点得到底下的。没有任务时也包着这一层：圆钮出来、收起时
/// `area` 还在树上原来的地方，列表的滚动位置、焦点不重建。
fn with_task_indicator(
    shell: &MainShell,
    area: Element<MainShell>,
    side: Align,
) -> Element<MainShell> {
    let margin = match side {
        Align::End => Edges {
            right: INDICATOR_MARGIN,
            bottom: INDICATOR_MARGIN,
            ..Edges::ZERO
        },
        Align::Start | Align::Center => Edges {
            left: INDICATOR_MARGIN,
            bottom: INDICATOR_MARGIN,
            ..Edges::ZERO
        },
    };
    let indicator = task_indicator(shell).map(|indicator| container(indicator).padding(margin));
    let parts = std::iter::once(area).chain(indicator.map(Element::from));
    layers(parts.collect())
        .align(side)
        .align_y(Align::End)
        .width(fill())
        .height(fill())
        .into()
}

/// 内容区：工具栏、文件、状态行，展开着的终端在最下面。
fn sheet(
    shell: &MainShell,
    start: Vec<Element<MainShell>>,
    end: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let files = match shell.browser.sidebar_visible() {
        true => panes(shell),
        false => with_task_indicator(shell, panes(shell), Align::Start),
    };
    // 超级输入框从工具栏下面弹出来，那一条不占高。
    let mut parts = vec![
        toolbar::toolbar(shell, start, end),
        super_box::super_box(shell),
        covered(shell, dock::with_dock(shell, files), true),
    ];
    parts.extend(bottom_bar::bottom_bar(shell));
    let content = tondo_ui::column(parts).width(fill()).height(fill()).into();
    terminal::with_terminal(shell, content)
}

/// 一个窗格，或者分屏时左右（上下）两个，按状态机记的比例分，中间的线拖着改。
fn panes(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let BrowserPaneLayout::Split {
        axis,
        first,
        second,
        ..
    } = browser.pane_layout
    else {
        return pane(shell, browser.active_pane_id());
    };
    let (first_portion, _) = browser
        .pane_layout
        .effective_split_portions(browser.split_axis_extent(axis));
    let axis = match axis {
        SplitAxis::Horizontal => Axis::Horizontal,
        SplitAxis::Vertical => Axis::Vertical,
    };
    split(axis, pane(shell, first), pane(shell, second))
        .share(f32::from(first_portion) / f32::from(SPLIT_PORTION_TOTAL))
        .lined()
        .min(SPLIT_MIN_PANE_SIZE, SPLIT_MIN_PANE_SIZE)
        .on_resize(|shell: &mut MainShell, share| {
            shell.dispatch(Message::SplitShareDragged(share));
        })
        .on_resized(|shell: &mut MainShell, share| {
            shell.dispatch(Message::SplitShareChosen(share));
        })
        .into()
}

/// 一个窗格：它的标签条（有两个以上标签时），在回收站里读出问题时一条提醒（空着也有），下面是它的文件区。
fn pane(shell: &MainShell, pane: BrowserPaneId) -> Element<MainShell> {
    let mut parts: Vec<Element<MainShell>> = tabs::tab_strip(shell, pane).into_iter().collect();
    if shell.browser.pane_tab(pane).location == BrowserLocation::Trash {
        parts.extend(trash_notice(shell).map(|notice| {
            container(notice)
                .padding(Edges {
                    left: CONTENT_INSET,
                    right: CONTENT_INSET,
                    bottom: CONTENT_INSET,
                    ..Edges::ZERO
                })
                .width(fill())
                .into()
        }));
    }
    // 筛选条在文件区外面：进出搜索时滑出来、收回去，结果在它下面换。
    let tab = shell.browser.pane_tab(pane);
    let bar = tab.open_search().map(|search| {
        // 还没搜：下面是这个文件夹的文件，不是结果。
        let results = tab.location.search().map_or(0, |_| tab.entries.len());
        container(search_bar(shell, search, results))
            .padding(Edges {
                left: CONTENT_INSET,
                right: CONTENT_INSET,
                ..Edges::ZERO
            })
            .width(fill())
            .into()
    });
    parts.push(Element::from(unfold(bar)).key(("筛选条", tab.id)));
    let files = container(files::files(shell, pane))
        .padding(Edges {
            left: CONTENT_INSET,
            right: CONTENT_INSET,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill());
    // 分栏和列表、图标是两种控件，整块换；列表和图标之间由列表自己变。条目都从原来的地方飞过去（[`bennu_tondo::entry_parts`]）。
    let view_mode = tab.view_mode();
    let files = Element::from(files).key(view_mode == BrowserViewMode::Columns);
    let files = swap(files).flying();
    // 文件区上按着 Ctrl 转滚轮换这种视图的疏密，和 Ctrl+= / Ctrl+- 是同一组档位；只在文件区上，
    // 侧栏、标签条上转不换。里面的滚动区按着 Ctrl 不滚，交到这里。
    let region = match view_mode {
        BrowserViewMode::List => ScrollbarRegion::PaneList(pane),
        BrowserViewMode::Icons => ScrollbarRegion::PaneIcons(pane),
        BrowserViewMode::Columns => ScrollbarRegion::ColumnBrowser(pane),
    };
    parts.push(
        gestures(files)
            .on_wheel(move |shell: &mut MainShell, wheel, _, _| {
                let delta = match wheel {
                    Wheel::Steps(steps) => {
                        bennu_ui_types::mouse::ScrollDelta::Lines { x: 0.0, y: steps }
                    }
                    Wheel::Distance(distance) => bennu_ui_types::mouse::ScrollDelta::Pixels {
                        x: 0.0,
                        y: distance,
                    },
                };
                shell.dispatch(Message::ViewDensityWheel(region.clone(), delta));
            })
            .wheel_needs_ctrl()
            .into(),
    );
    tondo_ui::column(parts).width(fill()).height(fill()).into()
}

/// 出错时窗口底下浮出来的一句：状态机定多久收起（指针停在上面不收），点「关闭」马上收。收起时还要往下落一会儿，
/// 落的时候照样写着原来那句。
fn error_notice(shell: &MainShell) -> Element<MainShell> {
    let mut last = shell.last_error.borrow_mut();
    let Some((error, generation)) = shell.browser.current_error_notification() else {
        return toast(last.clone(), false).into();
    };
    *last = format_middle_ellipsized_text(error, ERROR_MAX_CHARS);
    let dismiss = move |shell: &mut MainShell| {
        shell.dispatch(Message::GlobalErrorNotificationDismissed(generation));
    };
    toast(last.clone(), true)
        .occurrence(generation)
        .linger(ERROR_LINGER)
        .action(tr!("Close"), dismiss)
        .on_timeout(dismiss)
        .into()
}
