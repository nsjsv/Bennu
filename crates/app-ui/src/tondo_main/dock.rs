//! 右边的停靠栏：预览、信息、任务、快捷操作、文件夹树。哪几格、每格叠着哪几个、多高、锁没锁都是状态机记的那一份
//! （[`crate::right_dock`]）；手势由 Tondo 的栏认，认完把结果交给状态机。栏和文件区之间一道线，
//! 线上左右拖改宽。右键（面板里没有自己菜单的地方）开关各面板、锁定。

use bennu_preview::tondo_panel::no_preview;
use bennu_theme::icons::IconSymbol;
use tondo_ui::{
    container, context_menu, dock, fill, menu_item, row, space, split, Axis, DockDrop, Element,
    MenuItem, Tone,
};

use super::{dock_actions, dock_folders, dock_info, dock_tasks, MainShell};
use crate::app::dock_hover::DockHoverMessage;
use crate::app::right_dock::RightDockMessage;
use crate::app::main_window_preview::{PreviewSpot, PANEL_CONTENT_PADDING};
use crate::config::{MAX_RIGHT_DOCK_WIDTH, MIN_COLUMN_WIDTH, MIN_RIGHT_DOCK_WIDTH};
use crate::model::Message;
use crate::right_dock::dock_panel_label;
use crate::right_dock::{DockPanel, DropTarget};

/// 栏显示着时文件区右边挂上它。藏着时也包着这一层：开关栏时文件区还在树上原来的地方，列表的滚动位置、焦点不重建。
pub(super) fn with_dock(shell: &MainShell, panes: Element<MainShell>) -> Element<MainShell> {
    let layout = shell.browser.right_dock.layout();
    if !layout.is_visible() {
        return split(Axis::Horizontal, panes, None).into();
    }
    let mut cells = dock::<MainShell, DockPanel>();
    for group in layout.groups() {
        let tabs = group
            .panels()
            .iter()
            .map(|panel| (dock_panel_label(*panel), *panel));
        let active = group.active_panel();
        cells = cells.cell(
            tabs,
            active,
            f32::from(group.portion()),
            panel(shell, active),
        );
    }
    let cells = cells
        .on_select(|shell: &mut MainShell, panel| {
            dispatch(shell, RightDockMessage::PanelChosen(panel))
        })
        .on_resize(|shell: &mut MainShell, upper, share| {
            dispatch(shell, RightDockMessage::SplitDragged(upper, share));
        })
        .on_resized(|shell: &mut MainShell, upper, share| {
            dispatch(shell, RightDockMessage::SplitChosen(upper, share));
        });
    let cells: Element<MainShell> = match layout.is_locked() {
        true => cells.into(),
        false => cells
            .on_close(|shell: &mut MainShell, panel| {
                dispatch(shell, RightDockMessage::PanelClosed(panel));
            })
            .on_move(
                |shell: &MainShell, panel, drop| {
                    shell
                        .browser
                        .right_dock
                        .would_change_layout(panel, target(drop))
                },
                |shell: &mut MainShell, panel, drop| {
                    dispatch(shell, RightDockMessage::PanelMoved(panel, target(drop)));
                },
            )
            .into(),
    };
    let side = row![
        container(space(1, fill())).background(Tone::Outline),
        context_menu(cells, |shell: &MainShell| dock_menu(shell)),
    ]
    .width(fill())
    .height(fill());
    split(Axis::Horizontal, panes, Element::from(side))
        .end_at(layout.width())
        .min(MIN_COLUMN_WIDTH, MIN_RIGHT_DOCK_WIDTH)
        .max(MAX_RIGHT_DOCK_WIDTH)
        .on_resize(|shell: &mut MainShell, width| {
            dispatch(shell, RightDockMessage::WidthDragged(width));
        })
        .on_resized(|shell: &mut MainShell, width| {
            dispatch(shell, RightDockMessage::WidthChosen(width));
        })
        .into()
}

fn dispatch(shell: &mut MainShell, message: RightDockMessage) {
    shell.dispatch(Message::RightDock(message));
}

fn target(drop: DockDrop) -> DropTarget {
    match drop {
        DockDrop::Join(index) => DropTarget::Join(index),
        DockDrop::Gap(position) => DropTarget::Gap(position),
    }
}

/// 一格里显示着的面板。
fn panel(shell: &MainShell, panel: DockPanel) -> Element<MainShell> {
    match panel {
        DockPanel::Info => dock_info::info(shell),
        DockPanel::FolderTree => dock_folders::folders(shell),
        DockPanel::QuickActions => dock_actions::actions(shell),
        DockPanel::TaskLog => dock_tasks::tasks(shell),
        DockPanel::Preview => container(docked_preview(shell))
            .padding(PANEL_CONTENT_PADDING)
            .width(fill())
            .height(fill())
            .into(),
    }
}

/// 预览面板的内容；没有可画的（没选东西，或会话里的内容不是面板的目标）时写一句「选一项来预览」，画廊正画着一项时说
/// 在那边。
fn docked_preview(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let in_gallery = browser.preview_spot() == Some(PreviewSpot::Gallery);
    if in_gallery && browser.gallery_item(browser.active_pane_id()).is_some() {
        return no_preview(shell, IconSymbol::Gallery, tr!("Shown in the gallery"));
    }
    match browser.main_window_shows_preview() {
        true => bennu_preview::tondo_panel::docked_preview(shell),
        false => no_preview(shell, IconSymbol::Eye, tr!("Select an item to preview")),
    }
}

/// 栏的右键菜单：每个面板一行（勾着的是在栏里，点了开关），再是锁定、显示指针停着的项目。面板里多出来的那一段
/// 由面板自己接在后面。
pub(super) fn dock_menu(shell: &MainShell) -> Vec<MenuItem<MainShell>> {
    let browser = &shell.browser;
    let layout = browser.right_dock.layout();
    let mut items: Vec<MenuItem<MainShell>> = DockPanel::ALL
        .into_iter()
        .map(|panel| {
            menu_item(dock_panel_label(panel))
                .checked(layout.contains(panel))
                .on_press(move |shell: &mut MainShell| {
                    dispatch(shell, RightDockMessage::PanelToggled(panel));
                })
        })
        .collect();
    items.push(
        menu_item(tr!("Lock Panels"))
            .checked(layout.is_locked())
            .on_press(|shell: &mut MainShell| dispatch(shell, RightDockMessage::LockToggled)),
    );
    items.push(
        menu_item(tr!("Show Hovered Items"))
            .checked(browser.user_config().dock_shows_hovered_item)
            .on_press(|shell: &mut MainShell| {
                shell.dispatch(Message::DockHover(DockHoverMessage::ShowHoveredItemToggled));
            }),
    );
    items
}
