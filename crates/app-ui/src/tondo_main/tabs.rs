//! 标签条：分屏时两边都有，看得出哪边是哪个文件夹；没分屏、又只有一个标签时不占地方。现在这个标签底下垫着一块（换了标签时滑过去）、带关闭按钮，别的按下换过去，中键关掉；按住横着拖换
//! 顺序（`reorder_row`，松手报给状态机挪）；拉出标签条它离开原位跟着指针走，松手是分屏：拉到窗格的边上分到那一边，拉到另
//! 一个窗格上挪过去，别处飞回原位。文件
//! 拖到标签上放进它看着的文件夹（回收站标签是扔掉），停半秒换过去。

use std::rc::Rc;

use tondo_ui::{
    container, fill, icon, icon_button, reorder_row, row, stretch, text, tooltip, Align, Corner,
    Edges, Element, Landing, Length, Pull, Tone, CONTROL_HEIGHT,
};

use bennu_theme::icons::IconSymbol;

use super::files::dropped_into;
use super::MainShell;
use crate::model::{BrowserPaneId, BrowserTab, FileDropTarget, Message, TabFileDropTarget};
use crate::view::tab_title;

const TAB_HEIGHT: f32 = 34.0;
const TAB_ICON: f32 = 16.0;
/// 关闭按钮连它前面的空一共多宽。
const CLOSE_WIDTH: f32 = 8.0 + CONTROL_HEIGHT;
/// 标签多了名字最多省略到这么窄，再多就横着滚。
const TAB_LEAST: f32 = 140.0;
/// 上面是分界线时离它多远；挨着顶栏的不用留，顶栏里的按钮离底边就有这么远。
const BELOW_DIVIDER: f32 = 7.0;

pub(super) fn tab_strip(shell: &MainShell, pane_id: BrowserPaneId) -> Option<Element<MainShell>> {
    let browser = &shell.browser;
    let pane = browser.pane_view(pane_id).expect("画的窗格都是现在有的");
    if pane.tabs.len() == 1 && browser.other_pane_id().is_none() {
        return None;
    }
    let pane_id = pane.id;
    let tabs = pane.tabs.iter().map(|tab_state| {
        let tab_id = tab_state.id;
        let tab = tab_face(shell, pane_id, tab_state);
        let tab: Element<MainShell> = match tab_state.file_drop_destination() {
            Some(destination) => {
                let target = FileDropTarget::Tab(TabFileDropTarget {
                    pane_id,
                    tab_id,
                    destination,
                });
                dropped_into(tab, target)
                    .lit(Corner::Control)
                    // 拖着停半秒换到这个标签，接着往它看着的文件夹里拖。
                    .on_rest(move |shell: &mut MainShell| {
                        shell.dispatch(Message::TabChosen(pane_id, tab_id));
                    })
                    .into()
            }
            None => tab,
        };
        tab.key(tab_id)
    });
    // 松手时按画这一回的顺序认是哪两个：状态机按 id 挪，这期间关掉了的不挪。
    let ids: Rc<[usize]> = pane.tabs.iter().map(|tab| tab.id).collect();
    let (chosen, closed, moved) = (Rc::clone(&ids), Rc::clone(&ids), Rc::clone(&ids));
    let (carried, pulled) = (Rc::clone(&ids), ids);
    let tabs = reorder_row(tabs.collect())
        .gap(4.0)
        .least(TAB_LEAST)
        .selected(Some(pane.active_tab_index()))
        // 按下就换过去，拖着排由标签条自己认，状态机不留着拖动。
        .on_select(move |shell: &mut MainShell, index| {
            shell.dispatch(Message::TabChosen(pane_id, chosen[index]));
        })
        .on_middle_press(move |shell: &mut MainShell, index| {
            shell.dispatch(Message::TabCloseRequested(pane_id, closed[index]));
        })
        .on_pull(
            move |shell: &MainShell, index| {
                let pane = shell.browser.pane_view(pane_id);
                let mut tabs = pane.expect("画的窗格都是现在有的").tabs.iter();
                let tab = tabs.find(|tab| tab.id == carried[index]);
                tab_face(shell, pane_id, tab.expect("画的标签都是现在有的"))
            },
            move |shell: &mut MainShell, index, pull| {
                shell.dispatch(match pull {
                    Pull::At(x, y) => {
                        let position = bennu_ui_types::Point::new(x, y);
                        Message::TabPulled(pane_id, pulled[index], position)
                    }
                    Pull::Back => Message::TabPulledBack,
                    Pull::Dropped => Message::TabPullDropped,
                });
                match shell.browser.pulled_tab_landing() {
                    Some(_) => Landing::Taken,
                    None => Landing::Refused,
                }
            },
        )
        .on_move(move |shell: &mut MainShell, from, to| {
            shell.dispatch(Message::TabMoved(pane_id, moved[from], moved[to]));
        });
    let top = match browser.pane_is_topmost(pane_id) {
        true => 0.0,
        false => BELOW_DIVIDER,
    };
    Some(
        container(tabs)
            .padding(Edges {
                top,
                left: 12.0,
                right: 12.0,
                ..Edges::ZERO
            })
            .width(fill())
            .into(),
    )
}

/// 一个标签的样子：图标、名字，现在这个后面带关闭按钮；字亮着的只有正用着的那个窗格里的这一个。拉出标签条跟着指针走的也是这个样子。
fn tab_face(shell: &MainShell, pane_id: BrowserPaneId, tab: &BrowserTab) -> Element<MainShell> {
    let (symbol, title) = tab_title(&tab.location);
    let tab_id = tab.id;
    let pane = shell.browser.pane_view(pane_id);
    let active = tab_id == pane.expect("画的窗格都是现在有的").active_tab_id;
    let tone = match active && pane_id == shell.browser.active_pane_id() {
        true => Tone::Text,
        false => Tone::Muted,
    };
    let label = row![
        icon(shell.pictures.symbol(symbol))
            .size(TAB_ICON)
            .tone(tone),
        text(title).tone(tone).width(Length::Shrink),
    ];
    let close = active.then(|| {
        let close = icon_button(shell.pictures.symbol(IconSymbol::Close));
        let close = close.on_press(move |shell: &mut MainShell| {
            shell.dispatch(Message::TabCloseRequested(pane_id, tab_id));
        });
        container(tooltip(close, tr!("Close Tab")))
            .align_x(Align::End)
            .width(fill())
            .into()
    });
    // 关闭按钮先占地方，名字用剩下的，放不下省略。
    row![
        label.gap(8.0).align(Align::Center).width(Length::Shrink),
        stretch(close, CLOSE_WIDTH),
    ]
    .align(Align::Center)
    .padding(Edges {
        left: 10.0,
        right: 4.0,
        ..Edges::ZERO
    })
    .height(TAB_HEIGHT)
    .into()
}

/// 指针在窗口里的哪（逻辑像素）交给状态机：拖工具栏的项按它量。
pub(super) fn pointer_at(shell: &mut MainShell, x: f32, y: f32) {
    shell.dispatch(Message::PointerDragged(bennu_ui_types::Point::new(x, y)));
}
