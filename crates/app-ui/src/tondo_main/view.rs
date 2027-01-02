//! Tondo 画的主窗口：侧栏、工具栏、文件区、状态行。侧栏的两种样子（嵌入、悬浮）见 [`bennu_tondo::rail`]。

use std::time::Duration;

use bennu_theme::window_controls::WindowControlSide;
use bennu_tondo::rail::beside_rail;
use bennu_tondo::window_controls::{window_controls, APART};
use tondo_ui::{
    column, come_and_go, container, drag_window, fill, gestures, landing_area, layers, scroll,
    space, split, stretch, swap, toast, unfold, Align, Axis, Edges, Element, Stretch, Wheel,
    CONTROL_HEIGHT,
};

use super::search_bar::search_bar;
use super::tag_bar::tag_bar;
use super::task_indicator::{task_indicator, INDICATOR_MARGIN, INDICATOR_ROOM};
use super::toolbar::{self, settings_button};
use super::toolbar_editing::{self, dimmed_rail, with_palette};
use super::trash_notice::trash_notice;
use super::{
    bottom_bar, dialogs, dock, files, shelf, sidebar, super_box, tabs, tag_editor, terminal,
    MainShell,
};
use crate::app::toolbar::HEADER_HEIGHT;
use crate::config::{MAX_SIDEBAR_WIDTH, MIN_COLUMN_WIDTH, MIN_SIDEBAR_WIDTH};
use crate::formatting::format_middle_ellipsized_text;
use crate::model::search::TagsView;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserPaneLayout, BrowserTab, BrowserViewMode, Message,
    SearchWorkspaceState, SplitAxis, SPLIT_MIN_PANE_SIZE, SPLIT_PORTION_TOTAL,
};

/// 侧栏里的项离侧栏两边多远（逻辑像素）：选中那块不贴着边。
pub(super) const RAIL_INSET: f32 = 10.0;
/// 齿轮离侧栏右边多远：它的图标离右边和书架的图标离左边一样，也正在下面分组标题的加号上头。
const GEAR_INSET: f32 = RAIL_INSET + (shelf::EMPTY_WIDTH - CONTROL_HEIGHT) / 2.0;
const CONTENT_INSET: f32 = 8.0;
/// 窗格窄时「所有标签」那一列最窄让到多宽（逻辑像素）。
const MIN_TAG_COLUMN_WIDTH: f32 = 140.0;
/// 侧栏顶上那一条里按钮之间隔多远（逻辑像素）。
const HEADER_GAP: f32 = 4.0;
/// 出错提示最多这么多字（三四行），长了从中间省略。
const ERROR_MAX_CHARS: usize = 240;
/// 出错提示停多久，字越多停得越久：来得及读完。
const ERROR_LINGER: Duration = Duration::from_secs(5);
const ERROR_LINGER_PER_CHAR: Duration = Duration::from_millis(25);
/// 「已移到回收站 · 撤销」停多久：看清了再把手挪过去点，要比一句话久一点。
const UNDO_LINGER: Duration = Duration::from_secs(6);

pub(super) fn main_window(shell: &MainShell) -> Element<MainShell> {
    // 停靠栏的视频铺满主窗口：只有视频，按预览窗口那套画（浮动条、四周黑、停住藏光标）。
    if shell.browser.main_window_shows_video_fullscreen() {
        return bennu_preview::tondo_panel::window_preview(shell);
    }
    // 对话框、出错的提示不占地方，盖在上面。
    let window = column![dialogs::dialogs(shell), notice_below(shell), body(shell)];
    // 拉着标签时，松手会分到的那一边：状态机按窗口里的位置算好。
    let landing = shell.browser.pulled_tab_landing();
    let landing = landing.map(|area| (area.x, area.y, area.width, area.height));
    layers(vec![
        window.into(),
        landing_area(landing).into(),
        toolbar_editing::drag_ghost(shell),
    ])
    .into()
}

/// 侧栏收着时滑到窗口左边外面，顶上那一条（窗口按钮、设置）留在原处，工具栏给它让出地方。
fn body(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let style = browser.user_config().sidebar_style;
    let rail = || dimmed_rail(shell, rail_content(shell), style);
    let rail = browser.sidebar_visible().then(rail);
    let (header, header_width) = rail_header(shell);
    let covered = match rail {
        Some(_) => None,
        None => Some(space(0, 0).into()),
    };
    beside_rail(style, rail, sheet(shell, stretch(covered, header_width)))
        .header(header, header_width)
        .at(browser.sidebar_width_when_shown)
        .min(MIN_SIDEBAR_WIDTH, MIN_COLUMN_WIDTH)
        .max(MAX_SIDEBAR_WIDTH)
        .on_resize(|shell: &mut MainShell, width| {
            shell.dispatch(Message::SidebarWidthDragged(width));
        })
        .on_resized(|shell: &mut MainShell, width| {
            shell.dispatch(Message::SidebarWidthChosen(width));
        })
        .into()
}

/// 侧栏顶上和工具栏一样高的一条：左边的窗口按钮、书架、设置，和它最窄能到多宽（逻辑像素）。侧栏窄得放不下书架时（窗口
/// 按钮也在左边）不画它。
fn rail_header(shell: &MainShell) -> (Element<MainShell>, f32) {
    let config = &shell.browser.user_config().window_controls;
    let (left, controls_width) = match config.shown_on(WindowControlSide::Left).count() {
        0 => (RAIL_INSET, 0.0),
        count => (
            RAIL_INSET + 2.0,
            count as f32 * (CONTROL_HEIGHT + HEADER_GAP) + APART,
        ),
    };
    let others = left + controls_width + CONTROL_HEIGHT + HEADER_GAP + GEAR_INSET;
    let browser = &shell.browser;
    let room = match browser.sidebar_visible() {
        true => browser.sidebar_width_when_shown - others,
        false => shelf::wanted_width(shell),
    };
    let (middle, middle_width) = match room >= shelf::EMPTY_WIDTH {
        true => (shelf::shelf(shell), room),
        false => (space(0, 0).into(), 0.0),
    };
    let least = others + middle_width;
    let controls = window_controls(
        config,
        WindowControlSide::Left,
        shell.window_state,
        HEADER_GAP,
    );
    let mut items: Vec<Element<MainShell>> = controls.into_iter().collect();
    items.push(container(middle).width(fill()).into());
    items.push(settings_button(shell));
    let header = drag_window(
        tondo_ui::row(items)
            .gap(HEADER_GAP)
            .align(Align::Center)
            .padding(Edges {
                left,
                right: GEAR_INSET,
                ..Edges::ZERO
            })
            .width(fill())
            .height(HEADER_HEIGHT),
    );
    (header.into(), least)
}

/// 侧栏里：给顶上那一条（[`rail_header`]）空出来，下面是位置。
fn rail_content(shell: &MainShell) -> Element<MainShell> {
    let indicator = task_indicator(shell);
    let room = indicator.is_some().then(|| space(0, INDICATOR_ROOM).into());
    let places = column![sidebar::sidebar(shell), unfold(room)].width(fill());
    column![
        space(0, HEADER_HEIGHT),
        with_task_indicator(
            // 侧栏放不下（标签多、设备多）时上下滚。
            container(scroll(places).hiding_bar(RAIL_INSET).keeping_end())
                .padding(Edges {
                    left: RAIL_INSET,
                    ..Edges::ZERO
                })
                .width(fill())
                .height(fill())
                .into(),
            indicator,
            Align::End,
        ),
    ]
    .width(fill())
    .height(fill())
    .into()
}

/// 在 `area` 的下面一角压着任务圆钮：侧栏的右下角（`Align::End`），侧栏藏起来时文件区的左下角（`Align::Start`）。圆钮只占
/// 它自己那一块，别处照样点得到底下的；来去时淡入淡出。没有时也包着这一层：`area` 还在树上原来的地方，列表的滚动位置、
/// 焦点不重建。
fn with_task_indicator(
    area: Element<MainShell>,
    indicator: Option<Element<MainShell>>,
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
    let indicator = indicator.map(|indicator| container(indicator).padding(margin).into());
    layers(vec![area, come_and_go(indicator).into()])
        .align(side)
        .align_y(Align::End)
        .width(fill())
        .height(fill())
        .into()
}

/// 内容区：工具栏（最前面是 `room`，给压在左上角的那一条让的地方）、文件、状态行，展开着的终端在最下面。
fn sheet(shell: &MainShell, room: Stretch<MainShell>) -> Element<MainShell> {
    let indicator = match shell.browser.sidebar_visible() {
        true => None,
        false => task_indicator(shell),
    };
    let files = with_task_indicator(panes(shell), indicator, Align::Start);
    let content = column![
        toolbar::toolbar(shell, room),
        // 超级输入框、「标签…」浮窗从工具栏下面弹出来，那一条不占高。
        super_box::super_box(shell),
        tag_editor::tag_editor(shell),
        with_palette(shell, dock::with_dock(shell, files)),
        unfold(bottom_bar::bottom_bar(shell)),
    ];
    let content = content.width(fill()).height(fill()).into();
    terminal::with_terminal(shell, content)
}

/// 一个窗格，或者分屏时左右（上下）两个，按状态机记的比例分，中间的线拖着改。窗格按 id 认：分开、关掉一个时，留下的还是
/// 原来那一个，滚动位置、焦点都在。
fn panes(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let pane = |id| pane(shell, id).key(id);
    let BrowserPaneLayout::Split {
        axis,
        first,
        second,
        ..
    } = browser.pane_layout
    else {
        let alone = pane(browser.active_pane_id());
        return split(Axis::Horizontal, alone, None).into();
    };
    let (first_portion, _) = browser
        .pane_layout
        .effective_split_portions(browser.split_axis_extent(axis));
    let axis = match axis {
        SplitAxis::Horizontal => Axis::Horizontal,
        SplitAxis::Vertical => Axis::Vertical,
    };
    split(axis, pane(first), pane(second))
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

/// 一个窗格：它的标签条（分屏时，或者有两个以上标签时），在回收站里读出问题时一条提醒（空着也有），下面是它的文件区。
fn pane(shell: &MainShell, pane: BrowserPaneId) -> Element<MainShell> {
    let view = shell.browser.pane_view(pane);
    let tab_index = view.expect("画的窗格都是现在有的").active_tab_index();
    let tab = shell.browser.pane_tab(pane);
    let in_trash = tab.location == BrowserLocation::Trash;
    let notice = in_trash.then(|| trash_notice(shell)).flatten();
    let notice = notice.map(|notice| {
        container(notice)
            .padding(Edges {
                left: CONTENT_INSET,
                right: CONTENT_INSET,
                bottom: CONTENT_INSET,
                ..Edges::ZERO
            })
            .width(fill())
            .into()
    });
    let mut parts: Vec<Element<MainShell>> = vec![
        unfold(tabs::tab_strip(shell, pane)).into(),
        unfold(notice).into(),
    ];
    // 筛选条在文件区外面：进出搜索时滑出来、收回去，结果在它下面换。
    let filtering = tab.open_search().filter(|search| search.shows_filters());
    let bar = filtering.map(|search| {
        // 还没搜：下面是这个文件夹的文件，不是结果。
        let results = tab.location.search().map_or(0, |_| tab.entries.len());
        let bar = container(search_bar(shell, pane, search, results))
            .padding(Edges {
                left: CONTENT_INSET,
                right: CONTENT_INSET,
                ..Edges::ZERO
            })
            .width(fill());
        Element::from(bar).key(tab.id)
    });
    let files = container(files::files(shell, pane))
        .padding(Edges {
            left: CONTENT_INSET,
            right: CONTENT_INSET,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill());
    // 分栏、画廊、紧凑各是一种控件，整块换；列表、图标、平铺、内容是同一个列表，由它自己变。条目都从原来的地方飞过去（[`bennu_tondo::entry_parts`]）。
    let view_mode = tab.view_mode();
    let widget = match view_mode {
        BrowserViewMode::List
        | BrowserViewMode::Icons
        | BrowserViewMode::Tiles
        | BrowserViewMode::Content => "list",
        BrowserViewMode::Compact => "compact",
        BrowserViewMode::Columns => "columns",
        BrowserViewMode::Gallery => "gallery",
    };
    let files = Element::from(files).key(widget);
    // 换到别的标签：旧的淡掉，新的从它在标签条上的那一边挪过来。
    let files = Element::from(swap(files).flying()).key(tab.id);
    let files = swap(files).in_row(tab_index);
    // 文件区上按着 Ctrl 转滚轮换这种视图的疏密，和 Ctrl+= / Ctrl+- 是同一组档位；只在文件区上，
    // 侧栏、标签条上转不换。里面的滚动区按着 Ctrl 不滚，交到这里。
    let files = gestures(files)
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
            shell.dispatch(Message::ViewDensityWheel(view_mode, delta));
        })
        .wheel_needs_ctrl();
    let tags_in_use = tab.location.search().filter(|search| {
        let on_tags = search.tags_view().is_some();
        on_tags && !search.filters.tags.is_empty()
    });
    let tag_bar = tags_in_use.map(|search| {
        let bar = container(tag_bar(shell, pane, search))
            .padding(Edges {
                left: CONTENT_INSET,
                right: CONTENT_INSET,
                ..Edges::ZERO
            })
            .width(fill());
        Element::from(bar).key(tab.id)
    });
    let results = column![unfold(tag_bar), unfold(bar), files]
        .width(fill())
        .height(fill());
    // 「所有标签」一页旁边的那一列从左边滑出来，筛选条和文件一起让开。
    let tags = tags_listed_beside(tab).map(|search| sidebar::tag_column(shell, pane, search));
    let tags = tags.map(|tags| tags.key("标签"));
    let beside = split(Axis::Horizontal, tags, Element::from(results).key("文件"))
        .at(sidebar::TAG_COLUMN_WIDTH)
        .min(MIN_TAG_COLUMN_WIDTH, MIN_COLUMN_WIDTH)
        .lined();
    parts.push(beside.into());
    tondo_ui::column(parts).width(fill()).height(fill()).into()
}

/// 「所有标签」一页：文件左边有一列全部标签。
fn tags_listed_beside(tab: &BrowserTab) -> Option<&SearchWorkspaceState> {
    let search = tab.location.search()?;
    (search.tags_view() == Some(TagsView::All)).then_some(search)
}

/// 窗格里横着滚的内容能滑到自己左边多远（逻辑像素）：最左边的一直到窗口的边，隔着悬浮的侧栏透出来；侧栏贴着边时到
/// 侧栏为止。收着侧栏时也照它露着算：正往外滑的侧栏底下还透着这些内容。左边列着标签时到那一列为止。
pub(super) fn room_under_rail(shell: &MainShell, pane: BrowserPaneId) -> f32 {
    let beside_tags = tags_listed_beside(shell.browser.pane_tab(pane)).is_some();
    match shell.browser.pane_is_leftmost(pane) && !beside_tags {
        true => shell.browser.sidebar_width_with_margins() + CONTENT_INSET,
        false => 0.0,
    }
}

/// 窗口底下浮出来的一句，同时只有一句：出错了说为什么，点「关闭」马上收；没出错，刚把东西挪到了看不见的地方就说去了哪，
/// 点「撤销」拿回来。停够了自己收（指针停在上面不收）。收起时还要往下落一会儿，落的时候照样写着原来那句。
fn notice_below(shell: &MainShell) -> Element<MainShell> {
    let mut last = shell.last_notice.borrow_mut();
    if let Some((error, generation)) = shell.browser.current_error_notification() {
        let error = format_middle_ellipsized_text(error, ERROR_MAX_CHARS);
        let linger = ERROR_LINGER + ERROR_LINGER_PER_CHAR * error.chars().count() as u32;
        let dismiss = Message::GlobalErrorNotificationDismissed(generation);
        *last = (error, tr!("Close"));
        // 两种各数各的，错开不撞。
        return risen(&last, 2 * generation, linger, dismiss.clone(), dismiss);
    }
    if let Some((sentence, revision)) = shell.browser.undo_offer() {
        *last = (sentence.to_owned(), tr!("Undo"));
        let passed = Message::UndoOfferPassed(revision);
        let undo = Message::UndoFileOperations(1);
        return risen(&last, 2 * revision + 1, UNDO_LINGER, undo, passed);
    }
    let (sentence, label) = last.clone();
    toast(sentence, false).action(label, |_| {}).into()
}

/// 窗口底下现在浮着一句没有。
pub(super) fn says_below(shell: &MainShell) -> bool {
    let browser = &shell.browser;
    browser.current_error_notification().is_some() || browser.undo_offer().is_some()
}

/// 升起来的一句 `sentence`，旁边写着 `label`。
fn risen(
    (sentence, label): &(String, String),
    occurrence: u64,
    linger: Duration,
    pressed: Message,
    passed: Message,
) -> Element<MainShell> {
    toast(sentence.clone(), true)
        .occurrence(occurrence)
        .linger(linger)
        .action(label.clone(), move |shell: &mut MainShell| {
            shell.dispatch(pressed.clone());
        })
        .on_timeout(move |shell: &mut MainShell| shell.dispatch(passed.clone()))
        .into()
}
