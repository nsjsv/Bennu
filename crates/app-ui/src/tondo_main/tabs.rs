//! 标签条：只有一个标签时不占地方。现在这个标签是凸起的一块、带关闭按钮，别的按下换过去，中键关掉；按住横着拖换
//! 顺序（`reorder_row`，松手报给状态机挪）；按住 Ctrl+Shift 拖出去是分屏（和 iced 版一样，见 [`split_drag`]）。文件
//! 拖到标签上放进它看着的文件夹（回收站标签是扔掉），停半秒换过去。

use std::rc::Rc;

use tondo_ui::{
    container, fill, gestures, icon, icon_button, reorder_row, row, text, tooltip, Align, Corner,
    Edges, Element, Length, Tone,
};

use bennu_theme::icons::IconSymbol;

use super::files::dropped_into;
use super::MainShell;
use crate::model::{BrowserPaneId, FileDropTarget, Message, TabFileDropTarget};
use crate::view::tab_title;

const TAB_HEIGHT: f32 = 34.0;
const TAB_ICON: f32 = 16.0;
/// 标签多了名字最多省略到这么窄，再多就横着滚。
const TAB_LEAST: f32 = 140.0;

pub(super) fn tab_strip(shell: &MainShell, pane_id: BrowserPaneId) -> Option<Element<MainShell>> {
    let browser = &shell.browser;
    let pane = browser.pane_view(pane_id).expect("画的窗格都是现在有的");
    if pane.tabs.len() <= 1 {
        return None;
    }
    let pane_id = pane.id;
    let modifiers = browser.keyboard_modifiers;
    let splitting = (modifiers.control() && modifiers.shift()) || browser.splitting_tab();
    let tabs = pane.tabs.iter().map(|tab_state| {
        let (symbol, title) = tab_title(&tab_state.location);
        let tab_id = tab_state.id;
        let active = tab_id == pane.active_tab_id;
        let tone = match active {
            true => Tone::Text,
            false => Tone::Muted,
        };
        let mut label = vec![
            Element::from(
                icon(shell.pictures.symbol(symbol))
                    .size(TAB_ICON)
                    .tone(tone),
            ),
            // 关闭按钮先占地方，名字用剩下的，放不下省略。
            container(text(title).tone(tone))
                .width(Length::Shrink)
                .into(),
        ];
        if active {
            label.push(
                tooltip(
                    icon_button(shell.pictures.symbol(IconSymbol::Close)).on_press(
                        move |shell: &mut MainShell| {
                            shell.dispatch(Message::TabCloseRequested(pane_id, tab_id));
                        },
                    ),
                    tr!("Close Tab"),
                )
                .into(),
            );
        }
        let tab = row(label)
            .gap(8.0)
            .align(Align::Center)
            .padding(Edges {
                left: 10.0,
                right: 4.0,
                ..Edges::ZERO
            })
            .height(TAB_HEIGHT);
        let tab = container(tab).corner(Corner::Control);
        let tab = match active {
            true => tab.background(Tone::Raised),
            false => tab,
        };
        let tab: Element<MainShell> = match splitting {
            true => split_drag(tab.into(), pane_id, tab_id),
            false => tab.into(),
        };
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
    let selected = pane
        .tabs
        .iter()
        .position(|tab| tab.id == pane.active_tab_id);
    // 松手时按画这一回的顺序认是哪两个：状态机按 id 挪，这期间关掉了的不挪。
    let ids: Rc<[usize]> = pane.tabs.iter().map(|tab| tab.id).collect();
    let (chosen, closed, moved) = (Rc::clone(&ids), Rc::clone(&ids), ids);
    let tabs = reorder_row(tabs.collect())
        .gap(4.0)
        .least(TAB_LEAST)
        .selected(selected)
        // 按下就换过去，拖着排由标签条自己认，状态机不留着拖动。
        .on_select(move |shell: &mut MainShell, index| {
            shell.dispatch(Message::TabChosen(pane_id, chosen[index]));
        })
        .on_middle_press(move |shell: &mut MainShell, index| {
            shell.dispatch(Message::TabCloseRequested(pane_id, closed[index]));
        })
        .on_move(move |shell: &mut MainShell, from, to| {
            shell.dispatch(Message::TabMoved(pane_id, moved[from], moved[to]));
        });
    Some(
        container(tabs)
            .padding(Edges {
                left: 12.0,
                right: 12.0,
                ..Edges::ZERO
            })
            .width(fill())
            .into(),
    )
}

/// 按住 Ctrl+Shift 时一个标签接自己的按下：标签条不拿它排顺序。按下、拖着报窗口里的指针，状态机按位置认要分到哪一边、
/// 画那一半的落点；松手分屏（没落在窗格区就不分）。按着时松开了 Ctrl+Shift 也接着拖完。
fn split_drag(
    tab: Element<MainShell>,
    pane_id: BrowserPaneId,
    tab_id: usize,
) -> Element<MainShell> {
    gestures(tab)
        .in_window()
        .on_press(move |shell: &mut MainShell, x, y| {
            pointer_at(shell, x, y);
            shell.dispatch(Message::TabPressed(pane_id, tab_id));
        })
        .on_drag(pointer_at)
        .on_release(|shell: &mut MainShell| {
            shell.dispatch(Message::WindowPointerReleased(
                bennu_ui_types::event::Status::Ignored,
            ));
        })
        .into()
}

/// 指针在窗口里的哪（逻辑像素）交给状态机：拖标签、拖工具栏的项都按它量。
pub(super) fn pointer_at(shell: &mut MainShell, x: f32, y: f32) {
    let window = shell.browser.main_window_id();
    shell.dispatch(Message::CursorMoved {
        window,
        position: bennu_ui_types::Point::new(x, y),
    });
}
