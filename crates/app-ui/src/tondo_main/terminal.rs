//! 窗口底下的终端：底栏下面一块，上沿能拖高；几个标签时上面一排标签（名字是 shell 在的文件夹，后台标签有新输出时
//! 一个小圆点，×、中键关掉，按住拖着排），只有一个时右上角一个「+」。里面是终端网格，断开了底下压一条说为什么。文件拖到网格上打
//! 进带引号的路径。右键（程序没要鼠标时）复制、全选、清屏、新标签。开关、拖高、标签都是状态机那一份，和 iced 版
//! 一样。

use std::rc::Rc;

use tondo_ui::{
    container, context_menu, fill, icon, icon_button, layers, menu_item, reorder_row, row, space,
    split, text, text_input, tooltip, Align, Axis, ClipboardRead, Corner, Edges, Element, MenuItem,
    TextSize, Tone,
};

use bennu_theme::icons::IconSymbol;

use super::files::dropped_into;
use super::terminal_grid::terminal_grid;
use super::MainShell;
use crate::model::{FileDropTarget, Message};
use crate::terminal_panel::search::{SearchStep, TerminalSearch};
use crate::terminal_panel::session::SessionId;
use crate::terminal_panel::tabs::TerminalTab;
use crate::terminal_panel::view::terminal_panel_height;
use crate::terminal_panel::{TerminalPanelMessage, PANEL_HORIZONTAL_PADDING};

/// 终端上面文件区至少多高（逻辑像素）。
const MIN_ABOVE: f32 = 160.0;
/// 标签条多高、标签之间隔多远、未读的小圆点多大（逻辑像素）。
const TAB_STRIP_HEIGHT: f32 = 34.0;
const TAB_GAP: f32 = 4.0;
/// 标签多了最窄缩到这么宽，再多就横着滚。
const TAB_LEAST: f32 = 120.0;
const UNREAD_DOT: f32 = 6.0;
/// 回看搜索的输入框多宽（逻辑像素）。
const SEARCH_FIELD_WIDTH: f32 = 220.0;

/// `content`（工具栏、文件区、底栏）下面挂着终端。收着时也包着这一层（终端那一块是 0、拖不动）：开关终端时
/// 文件区还在树上原来的地方，列表的滚动位置、焦点不重建。
pub(super) fn with_terminal(shell: &MainShell, content: Element<MainShell>) -> Element<MainShell> {
    let browser = &shell.browser;
    let height = terminal_panel_height(browser);
    let Some(tab) = browser.terminal_panel.active_tab().filter(|_| height > 0.0) else {
        return split(Axis::Vertical, content, space(0, 0))
            .end_at(0.0)
            .into();
    };
    split(Axis::Vertical, content, drawer(shell, tab))
        .end_at(height)
        .min(MIN_ABOVE, 0.0)
        .on_resize(|shell: &mut MainShell, height| {
            dispatch(shell, TerminalPanelMessage::HeightDragged(height));
        })
        .into()
}

fn dispatch(shell: &mut MainShell, message: TerminalPanelMessage) {
    shell.dispatch(Message::TerminalPanel(message));
}

/// 终端那一块：上沿一道线、标签条（两个以上标签时）、网格。
fn drawer<'a>(shell: &'a MainShell, tab: &'a TerminalTab) -> Element<MainShell> {
    let browser = &shell.browser;
    let session = &tab.session;
    let theme = browser.theme(browser.main_window_id());
    let search = browser
        .terminal_panel
        .search
        .as_ref()
        .filter(|(owner, _)| *owner == session.id)
        .map(|(_, search)| search);
    let grid = terminal_grid(session, browser.terminal_has_keyboard(), search, &theme);
    let grid = dropped_into(grid, FileDropTarget::Terminal(session.id));
    let grid = container(context_menu(grid, terminal_menu))
        .padding(Edges {
            left: PANEL_HORIZONTAL_PADDING,
            right: PANEL_HORIZONTAL_PADDING,
            ..Edges::ZERO
        })
        .width(fill())
        .height(fill());
    // 网格总在第一个：标签条、加号、断开的提示出来收起时它不重建，屏幕上的选区、滚动不丢。
    let mut canvas: Vec<Element<MainShell>> = vec![grid.into()];
    let strip = browser.terminal_panel.tab_strip_visible();
    if !strip {
        canvas.push(container(add_button(shell)).padding(4.0).into());
    }
    if let Some(search) = search {
        canvas.push(
            container(search_bar(shell, search))
                .padding(Edges::symmetric(6.0, 12.0))
                .into(),
        );
    }
    let canvas = layers(canvas)
        .align(Align::End)
        .align_y(Align::Start)
        .width(fill())
        .height(fill());
    let mut parts: Vec<Element<MainShell>> = vec![canvas.into()];
    if let Some(reason) = session.disconnected() {
        parts.push(
            container(text(tr!("Disconnected: %1", reason)).tone(Tone::Danger))
                .padding(Edges::symmetric(4.0, 10.0))
                .background(Tone::DangerSoft)
                .width(fill())
                .into(),
        );
    }
    let canvas = layers(parts)
        .align_y(Align::End)
        .width(fill())
        .height(fill());
    let mut drawer: Vec<Element<MainShell>> =
        vec![container(space(fill(), 1)).background(Tone::Outline).into()];
    if strip {
        drawer.push(Element::from(tab_strip(shell)).key("tabs"));
    }
    drawer.push(Element::from(canvas).key("canvas"));
    container(tondo_ui::column(drawer).width(fill()).height(fill()))
        .background(Tone::Card)
        .width(fill())
        .height(fill())
        .into()
}

/// 一排标签：当前的那个是凸起的一块；后台有新输出的名字后面一个小圆点；每个都能关（×、中键），按住横着拖换顺序；
/// 最右边「+」。
fn tab_strip(shell: &MainShell) -> Element<MainShell> {
    let panel = &shell.browser.terminal_panel;
    let tabs: Vec<Element<MainShell>> = panel
        .tabs
        .iter()
        .map(|tab| {
            let id = tab.session.id;
            let active = panel.active_session_id == Some(id);
            let title = tab
                .directory
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| tab.directory.to_string_lossy().into_owned());
            let tone = match active {
                true => Tone::Text,
                false => Tone::Muted,
            };
            let mut label: Vec<Element<MainShell>> = vec![
                icon(shell.pictures.symbol(IconSymbol::Terminal))
                    .size(14.0)
                    .tone(tone)
                    .into(),
                container(text(title).tone(tone)).width(fill()).into(),
            ];
            if tab.has_unread_output {
                label.push(
                    container(space(UNREAD_DOT, UNREAD_DOT))
                        .background(Tone::Accent)
                        .corner(Corner::Round)
                        .into(),
                );
            }
            label.push(
                tooltip(
                    icon_button(shell.pictures.symbol(IconSymbol::Close)).on_press(
                        move |shell: &mut MainShell| {
                            dispatch(shell, TerminalPanelMessage::TabCloseRequested(id));
                        },
                    ),
                    tr!("Close Tab"),
                )
                .into(),
            );
            let label = row(label)
                .gap(8.0)
                .align(Align::Center)
                .padding(Edges {
                    left: 10.0,
                    right: 2.0,
                    ..Edges::ZERO
                })
                .width(fill())
                .height(TAB_STRIP_HEIGHT - 6.0);
            let tab = container(label).corner(Corner::Control).width(fill());
            let tab = match active {
                true => tab.background(Tone::Raised),
                false => tab,
            };
            Element::from(tab).key(id)
        })
        .collect();
    let selected = panel
        .tabs
        .iter()
        .position(|tab| panel.active_session_id == Some(tab.session.id));
    // 拖完松手时按画这一回的顺序认是哪两个：这期间关掉了的（shell 退出）状态机不挪。
    let ids: Rc<[SessionId]> = panel.tabs.iter().map(|tab| tab.session.id).collect();
    let (chosen, closed, moved) = (Rc::clone(&ids), Rc::clone(&ids), ids);
    let tabs = reorder_row(tabs)
        .gap(TAB_GAP)
        .least(TAB_LEAST)
        .selected(selected)
        // 按下就换过去：和 iced 版按下、松开一样，状态机不留着拖动，拖着排由标签条自己认。
        .on_select(move |shell: &mut MainShell, index| {
            dispatch(shell, TerminalPanelMessage::TabPressed(chosen[index]));
            dispatch(shell, TerminalPanelMessage::TabDragFinished);
        })
        .on_middle_press(move |shell: &mut MainShell, index| {
            dispatch(
                shell,
                TerminalPanelMessage::TabCloseRequested(closed[index]),
            );
        })
        .on_move(move |shell: &mut MainShell, from, to| {
            dispatch(
                shell,
                TerminalPanelMessage::TabDropped(moved[from], moved[to]),
            );
        })
        .width(fill());
    row![tabs, add_button(shell)]
        .gap(TAB_GAP)
        .align(Align::Center)
        .padding(Edges {
            left: PANEL_HORIZONTAL_PADDING,
            right: PANEL_HORIZONTAL_PADDING,
            ..Edges::ZERO
        })
        .width(fill())
        .height(TAB_STRIP_HEIGHT)
        .into()
}

fn add_button(shell: &MainShell) -> Element<MainShell> {
    tooltip(
        icon_button(shell.pictures.symbol(IconSymbol::Plus)).on_press(|shell: &mut MainShell| {
            dispatch(shell, TerminalPanelMessage::TabAddRequested);
        }),
        tr!("New Terminal Tab"),
    )
    .into()
}

/// 程序没要鼠标时右键网格：复制（有选区时）、粘贴、全选、清屏、新标签。
fn terminal_menu(shell: &MainShell) -> Vec<MenuItem<MainShell>> {
    let selected = shell
        .browser
        .terminal_panel
        .active_tab()
        .is_some_and(|tab| tab.session.emulator.selection_string().is_some());
    let mut copy = menu_item(tr!("Copy")).icon(shell.pictures.symbol(IconSymbol::Copy));
    if selected {
        copy = copy.on_press(|shell: &mut MainShell| {
            dispatch(shell, TerminalPanelMessage::CopySelectionRequested);
        });
    }
    let action = |label: String, symbol: IconSymbol, message: TerminalPanelMessage| {
        menu_item(label)
            .icon(shell.pictures.symbol(symbol))
            .on_press(move |shell: &mut MainShell| dispatch(shell, message.clone()))
    };
    let paste = menu_item(tr!("Paste"))
        .icon(shell.pictures.symbol(IconSymbol::Copy))
        .on_press(|shell: &mut MainShell| {
            shell.read_clipboard(ClipboardRead::Clipboard, |shell, text| {
                dispatch(shell, TerminalPanelMessage::PasteReceived(text));
            });
        });
    vec![
        copy,
        paste,
        action(
            tr!("Select All"),
            IconSymbol::List,
            TerminalPanelMessage::SelectAllRequested,
        ),
        action(
            tr!("Clear"),
            IconSymbol::Trash,
            TerminalPanelMessage::ClearRequested,
        ),
        action(
            tr!("New Terminal Tab"),
            IconSymbol::Plus,
            TerminalPanelMessage::TabAddRequested,
        ),
    ]
}

/// 回看搜索（Ctrl+Shift+F）：输入框（回车往上找、Shift+回车往下、Esc 收起）、第几个、上一个、下一个、关。
fn search_bar<'a>(shell: &'a MainShell, search: &'a TerminalSearch) -> Element<MainShell> {
    let count = match search.position() {
        Some((current, total)) => tr!("%1 of %2", current, total),
        None if search.query().is_empty() => String::new(),
        None => tr!("No matches"),
    };
    let step = |symbol: IconSymbol, label: String, message: TerminalPanelMessage| {
        Element::from(tooltip(
            icon_button(shell.pictures.symbol(symbol))
                .on_press(move |shell: &mut MainShell| dispatch(shell, message.clone())),
            label,
        ))
    };
    container(
        row![
            text_input(search.query())
                .placeholder(tr!("Find in output"))
                .focused(true)
                .on_change(|shell: &mut MainShell, query| {
                    dispatch(shell, TerminalPanelMessage::SearchChanged(query));
                })
                .on_submit(|shell: &mut MainShell| {
                    dispatch(shell, TerminalPanelMessage::SearchSubmitted);
                })
                .on_cancel(|shell: &mut MainShell| {
                    dispatch(shell, TerminalPanelMessage::SearchClosed);
                })
                .width(SEARCH_FIELD_WIDTH),
            text(count).size(TextSize::Caption).tone(Tone::Muted),
            step(
                IconSymbol::ArrowUp,
                tr!("Previous Match"),
                TerminalPanelMessage::SearchStepped(SearchStep::Older),
            ),
            step(
                IconSymbol::ArrowDown,
                tr!("Next Match"),
                TerminalPanelMessage::SearchStepped(SearchStep::Newer),
            ),
            step(
                IconSymbol::Close,
                tr!("Close"),
                TerminalPanelMessage::SearchClosed,
            ),
        ]
        .gap(6.0)
        .align(Align::Center),
    )
    .padding(6.0)
    .background(Tone::Popover)
    .corner(Corner::Popover)
    .shadow(8.0)
    .into()
}
