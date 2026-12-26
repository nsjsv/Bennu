//! 书架在窗口里：拖着文件时亮出「放到书架」，放下了叠成一摞，点开列得出来；侧栏窄得放不下时不把顶上那条撑出去。

use std::path::PathBuf;

use tondo::{DragOrigin, InputEvent, PointerButton, Rect, Transfer, TransferKinds};
use tondo_ui::{Fluid, IconButton, Pile, MAIN_WINDOW};

use super::*;
use crate::model::BrowserViewMode;
use crate::tondo_main::test_window::Window;

/// 书架那一块在哪。
fn spot(window: &Window) -> Rect {
    let shelf = window.runtime.bounds_of::<Fluid<MainShell>>(MAIN_WINDOW);
    *shelf.first().expect("侧栏顶上有书架")
}

fn drag_in(window: &mut Window, origin: DragOrigin) {
    window.send(InputEvent::DragEntered {
        x: 700.0,
        y: 500.0,
        offered: TransferKinds::FILES,
        origin,
    });
}

#[test]
fn the_shelf_opens_up_while_files_are_dragged_and_piles_up_what_is_dropped() {
    let folder = tempfile::tempdir().expect("临时目录");
    let files: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt", "d.txt"]
        .map(|name| folder.path().join(name))
        .to_vec();
    for file in &files {
        std::fs::write(file, "").expect("写文件");
    }
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    let empty = spot(&window);
    assert_eq!(empty.width, EMPTY_WIDTH as i32);

    drag_in(&mut window, DragOrigin::OtherApp);
    let open = spot(&window);
    assert!(open.width >= 2 * empty.width, "{open:?}");
    window.send(InputEvent::Dropped {
        x: f64::from(open.x + open.width / 2),
        y: f64::from(open.y + open.height / 2),
        transfer: Ok(Transfer::Files(desktop_linux::file_uris(&files).into())),
        origin: DragOrigin::OtherApp,
    });
    window.work_until(|browser| browser.shelf.items().len() == files.len());
    window.settle();
    let holding = spot(&window);
    assert!(empty.width < holding.width && holding.width < open.width);
    let pile = window.runtime.bounds_of::<Pile<MainShell>>(MAIN_WINDOW)[0];
    assert!(pile.width > CARD as i32, "叠着露出几张：{pile:?}");

    let middle = (
        f64::from(holding.x + holding.width / 2),
        f64::from(holding.y + holding.height / 2),
    );
    window.press(middle, PointerButton::Primary);
    assert!(window.browser().shelf.is_open());
}

/// 书架的图标离侧栏左边、齿轮的图标离右边一样远。
#[test]
fn the_shelf_and_the_settings_button_mirror_each_other() {
    let window = Window::showing(BrowserViewMode::List, Vec::new());
    let shelf = spot(&window);
    let rail = window.browser().sidebar_width_when_shown as i32;
    let buttons = window
        .runtime
        .bounds_of::<IconButton<MainShell>>(MAIN_WINDOW);
    let gear = buttons
        .iter()
        .find(|button| button.x > shelf.x && button.x < rail && button.y < shelf.y + shelf.height)
        .expect("书架右边是齿轮");
    assert_eq!(
        shelf.x + shelf.width / 2,
        rail - (gear.x + gear.width / 2),
        "{shelf:?} {gear:?}"
    );
}

/// 拖着字、拖着压缩包里的文件经过窗口：书架不动。
#[test]
fn the_shelf_stays_quiet_for_what_it_cannot_take() {
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    let empty = spot(&window);
    window.send(InputEvent::DragEntered {
        x: 700.0,
        y: 500.0,
        offered: TransferKinds::TEXT,
        origin: DragOrigin::OtherApp,
    });
    assert_eq!(spot(&window), empty);
}
