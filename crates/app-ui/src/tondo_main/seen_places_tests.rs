//! 回到看过的地方，停在原来滚到的那里，离开时选中的还选着；新去一个地方从头看，什么都不选。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use tondo::accesskit::Role;
use tondo::{Application, Axis, InputEvent, Key, Modifiers, PointerButton, ScrollDelta};
use tondo_ui::{List, MAIN_WINDOW};

use super::test_window::{Window, EVERY_VIEW};
use super::MainShell;
use crate::app::FileBrowser;
use crate::model::{BrowserViewMode, Message};
use crate::shortcuts::ShortcutAction;

const FILES: usize = 300;

fn arrived(folder: PathBuf) -> impl Fn(&FileBrowser) -> bool {
    move |browser| {
        let tab = browser.tab();
        let read = tab.whole_shown_listing().is_some();
        tab.current_directory() == Some(folder.as_path()) && read
    }
}

/// `root` 里两个装满文件的文件夹，窗口看着头一个。
fn window(view_mode: BrowserViewMode, root: &Path) -> (Window, PathBuf, PathBuf) {
    let folders = ["here", "there"].map(|name| root.join(name));
    for folder in &folders {
        std::fs::create_dir_all(folder.join("inside")).unwrap();
        for index in 0..FILES {
            std::fs::write(folder.join(format!("{index:03}.txt")), "").unwrap();
        }
    }
    let [here, there] = folders;
    let mut window = Window::showing(view_mode, Vec::new());
    go(&mut window, &here);
    (window, here, there)
}

fn go(window: &mut Window, folder: &Path) {
    window.open_folder(folder.to_path_buf());
    window.work_until(arrived(folder.to_path_buf()));
    window.settle();
}

fn press(window: &mut Window, action: ShortcutAction, folder: &Path) {
    window.begin(move |shell| {
        let _runtime = shell.executor.enter();
        let pressed = shell.browser.invoke_shortcut(action);
        shell.spawn(pressed);
    });
    window.work_until(arrived(folder.to_path_buf()));
    window.settle();
}

/// 往下滚 `steps` 格，停稳。
fn scroll(window: &mut Window, steps: f64) {
    let area = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    window.send(InputEvent::Scroll {
        x: f64::from(area.x + area.width / 2),
        y: f64::from(area.y + area.height / 2),
        axis: Axis::Vertical,
        delta: ScrollDelta::Steps(steps),
    });
    window.settle();
}

/// 画着的各项是第几个、在多高：滚到了哪一看就知道。
fn shown(window: &mut Window) -> Vec<(Option<usize>, i64)> {
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let items = tree.nodes.iter().map(|(_, node)| node);
    items
        .filter(|node| node.role() == Role::ListBoxOption)
        .filter_map(|node| Some((node.position_in_set(), node.bounds()?.y0.round() as i64)))
        .collect()
}

/// 点 `name` 那一项，按着 `modifiers`。
fn click(window: &mut Window, name: &str, modifiers: Modifiers) {
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let mut items = tree.nodes.iter().map(|(_, node)| node);
    let item = items
        .find(|node| {
            node.role() == Role::ListBoxOption
                && node.label().is_some_and(|label| label.contains(name))
        })
        .unwrap_or_else(|| panic!("看不见 {name}"));
    let at = item.bounds().unwrap();
    let at = ((at.x0 + at.x1) / 2.0, (at.y0 + at.y1) / 2.0);
    window.send(InputEvent::Modifiers(modifiers));
    window.press(at, PointerButton::Primary);
    window.send(InputEvent::Modifiers(Modifiers::default()));
}

/// 选中的那几个、焦点在哪一个上。
fn selection(window: &Window) -> (HashSet<PathBuf>, Option<PathBuf>) {
    let tab = window.browser().tab();
    (tab.selected_paths.to_path_set(), tab.selected.clone())
}

const SCROLLING_DOWN: [BrowserViewMode; 3] = [
    BrowserViewMode::List,
    BrowserViewMode::Icons,
    BrowserViewMode::Columns,
];

#[test]
fn going_back_and_forward_stops_where_each_folder_was_scrolled_to() {
    for view_mode in SCROLLING_DOWN {
        let root = tempfile::tempdir().unwrap();
        let (mut window, here, there) = window(view_mode, root.path());
        let top = shown(&mut window);
        scroll(&mut window, 12.0);
        let left = shown(&mut window);
        assert_ne!(left, top, "{view_mode:?}：滚了");

        go(&mut window, &there);
        assert_eq!(shown(&mut window), top, "{view_mode:?}：新去的从头看");
        press(&mut window, ShortcutAction::NavigateBack, &here);
        assert_eq!(shown(&mut window), left, "{view_mode:?}：后退");
        press(&mut window, ShortcutAction::NavigateForward, &there);
        assert_eq!(shown(&mut window), top, "{view_mode:?}：前进");
        go(&mut window, &here);
        assert_eq!(shown(&mut window), top, "{view_mode:?}：又新去一次，从头看");
    }
}

/// 全选、反选不动画面，不管有没有焦点、焦点是不是滚在外面：以前挪到头一个上，滚到底一按就跳回最上面。
#[test]
fn choosing_everything_or_the_rest_leaves_the_view_where_it_is() {
    for view_mode in EVERY_VIEW {
        for focused in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let (mut window, here, _) = window(view_mode, root.path());
            let top = shown(&mut window);
            if focused {
                window.key(Key::Home);
                window.settle();
            }
            scroll(&mut window, 12.0);
            let seen = shown(&mut window);
            assert_ne!(seen, top, "{view_mode:?}：滚了");
            for choice in [ShortcutAction::InvertSelection, ShortcutAction::SelectAll] {
                press(&mut window, choice, &here);
                assert_eq!(shown(&mut window), seen, "{view_mode:?} {focused} {choice:?}");
            }
            assert_eq!(window.browser().tab().selected_paths.len(), FILES + 1);
        }
    }
}

/// 往上走，刚出来的那个文件夹选中、在原来的地方；它要是滚在外面，照旧露出来。
#[test]
fn going_up_stops_where_the_parent_was_scrolled_to() {
    for (view_mode, steps) in [(BrowserViewMode::List, 12.0), (BrowserViewMode::Icons, 1.0)] {
        let root = tempfile::tempdir().unwrap();
        let here = root.path().join("here");
        for index in 0..40 {
            std::fs::create_dir_all(here.join(format!("a{index:02}"))).unwrap();
        }
        let (mut window, here, _) = window(view_mode, root.path());
        scroll(&mut window, steps);
        let left = shown(&mut window);
        go(&mut window, &here.join("inside"));
        press(&mut window, ShortcutAction::NavigateUp, &here);
        assert_eq!(window.chosen().as_deref(), Some("inside"));
        assert_eq!(shown(&mut window), left, "{view_mode:?}");

        scroll(&mut window, 100.0);
        let end = shown(&mut window);
        go(&mut window, &here.join("inside"));
        press(&mut window, ShortcutAction::NavigateUp, &here);
        assert_ne!(shown(&mut window), end, "{view_mode:?}：选中的看得见");
    }
}

#[test]
fn each_tab_keeps_the_place_it_was_scrolled_to() {
    for view_mode in SCROLLING_DOWN {
        // 两个标签看着同一个文件夹，也各停各的。
        for same in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let (mut window, here, there) = window(view_mode, root.path());
            press(&mut window, ShortcutAction::NewTab, &here);
            let other = if same { &here } else { &there };
            if !same {
                go(&mut window, other);
            }
            let top = shown(&mut window);
            let pane = window.browser().active_pane_id();
            let tabs = &window.browser().panes[0].tabs;
            let [first, second] = [tabs[0].id, tabs[1].id];
            let switch = |window: &mut Window, tab, folder: &Path| {
                window.run(Message::TabChosen(pane, tab));
                window.work_until(arrived(folder.to_path_buf()));
                window.settle();
            };
            switch(&mut window, first, &here);
            scroll(&mut window, 12.0);
            let left = shown(&mut window);
            assert_ne!(left, top);
            switch(&mut window, second, other);
            assert_eq!(shown(&mut window), top, "{view_mode:?}：没滚过的，{same}");
            switch(&mut window, first, &here);
            assert_eq!(shown(&mut window), left, "{view_mode:?}：切回来，{same}");
        }
    }
}

/// 选中的滚在外面也一样：停在原来的地方，不去找它。
#[test]
fn going_back_selects_what_was_selected_without_moving_to_it() {
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    for view_mode in SCROLLING_DOWN {
        let root = tempfile::tempdir().unwrap();
        let (mut window, here, there) = window(view_mode, root.path());
        click(&mut window, "001.txt", Modifiers::default());
        click(&mut window, "003.txt", ctrl);
        let chosen = selection(&window);
        assert_eq!(chosen.0.len(), 2, "{view_mode:?}");
        scroll(&mut window, 12.0);
        let left = shown(&mut window);

        go(&mut window, &there);
        assert_eq!(selection(&window), Default::default(), "{view_mode:?}");
        press(&mut window, ShortcutAction::NavigateBack, &here);
        assert_eq!(selection(&window), chosen, "{view_mode:?}：后退");
        assert_eq!(shown(&mut window), left, "{view_mode:?}：没去找选中的");
        press(&mut window, ShortcutAction::NavigateForward, &there);
        assert_eq!(selection(&window), Default::default(), "{view_mode:?}");
        go(&mut window, &here);
        assert_eq!(
            selection(&window),
            Default::default(),
            "{view_mode:?}：又新去一次，什么都不选"
        );
    }
}

/// 离开的工夫删掉的不再选着：接着按删除键、复制，动的只是看得见的。
#[test]
fn what_was_deleted_meanwhile_is_not_selected_again() {
    for view_mode in SCROLLING_DOWN {
        for gone in ["001.txt", "003.txt"] {
            let root = tempfile::tempdir().unwrap();
            let (mut window, here, there) = window(view_mode, root.path());
            click(&mut window, "001.txt", Modifiers::default());
            let ctrl = Modifiers {
                ctrl: true,
                ..Modifiers::default()
            };
            click(&mut window, "003.txt", ctrl);
            go(&mut window, &there);
            std::fs::remove_file(here.join(gone)).unwrap();
            press(&mut window, ShortcutAction::NavigateBack, &here);
            let (chosen, focus) = selection(&window);
            assert_eq!(chosen.len(), 1, "{view_mode:?}");
            assert!(!chosen.contains(&here.join(gone)), "{view_mode:?}");
            assert_ne!(focus, Some(here.join(gone)), "{view_mode:?}");
        }
    }
}

#[test]
fn going_back_in_columns_opens_the_columns_that_were_open() {
    let root = tempfile::tempdir().unwrap();
    let (mut window, here, there) = window(BrowserViewMode::Columns, root.path());
    let inside = here.join("inside");
    std::fs::write(inside.join("deep.txt"), "").unwrap();
    let read = |folder: PathBuf| {
        move |browser: &FileBrowser| {
            let open = browser.tab().expanded_directories.get(&folder);
            open.is_some_and(|open| !open.entries.is_empty())
        }
    };
    click(&mut window, "inside", Modifiers::default());
    window.work_until(read(inside.clone()));
    window.settle();
    click(&mut window, "deep.txt", Modifiers::default());
    let chosen = selection(&window);
    assert_eq!(chosen.1, Some(inside.join("deep.txt")));

    for gone in [false, true] {
        go(&mut window, &there);
        if gone {
            std::fs::remove_file(inside.join("deep.txt")).unwrap();
            std::fs::write(inside.join("other.txt"), "").unwrap();
        }
        window.begin(|shell| {
            let _runtime = shell.executor.enter();
            let back = shell.browser.invoke_shortcut(ShortcutAction::NavigateBack);
            shell.spawn(back);
        });
        window.work_until(read(inside.clone()));
        window.settle();
        let tab = window.browser().tab();
        assert_eq!(tab.current_directory(), Some(here.as_path()));
        assert_eq!(tab.deepest_open_column_directory, Some(inside.clone()));
        match gone {
            false => assert_eq!(selection(&window), chosen),
            true => assert_eq!(selection(&window), Default::default()),
        }
    }
}
