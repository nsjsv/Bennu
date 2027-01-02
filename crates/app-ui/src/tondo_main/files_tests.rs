//! 文件区在真的窗口里：点、滚、按右键，看状态机收到了什么。

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use desktop_linux::{FileAccess, FileClipboardOperation};
use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::accesskit::Role;
use tondo::{
    Application, Axis, Canvas, InputEvent, Key, KeyInput, Modifiers, PointerButton, ScrollDelta,
};
use tondo_ui::{IconButton, InPlace, List, ReorderRow, TextInput, MAIN_WINDOW};

use super::*;
use crate::app::toolbar::ToolbarMessage;
use crate::model::{
    ClipboardBatch, DirectoryCollectionPhase, ExpandedDirectoryStatus, HistoryEntry,
    LastSearchScope, LocationReadFailure, OperationTargets, ReadFailureReason,
    SearchWorkspaceSessionId,
};
use crate::shortcuts::{MoveStep, SelectionMove, ShortcutAction, ShortcutTarget};
use crate::tondo_main::preview_window::tests::shell_with;
use crate::tondo_main::test_window::{Window, EVERY_VIEW, SIZE};
use crate::ui_request::UiRequest;

fn entry(name: &str, kind: FileKind) -> DirectoryEntry {
    let path = Path::new("/files").join(name);
    DirectoryEntry::new(path, kind, EntryMetadata::default(), false)
}

/// 空文件夹里也有右键菜单：在里面新建、粘贴就靠它。哪种看法都一样。
#[test]
fn an_empty_folder_still_has_its_menu() {
    for view_mode in EVERY_VIEW {
        let mut window = Window::showing(view_mode, Vec::new());
        window.press(window.blank_of(0), PointerButton::Secondary);
        assert!(window.menu_is_open(), "{view_mode:?}");
    }
}

/// 读完的文件夹里来了新的，哪怕排在最后、哪怕原来是空的，也淡进来；还在读的就在那里，不一批批闪。哪种看法都一样。
#[test]
fn a_new_file_fades_in_wherever_it_lands_but_not_while_the_folder_is_read() {
    let named = |names: &[&str]| -> Vec<_> {
        let entries = names.iter().map(|name| entry(name, FileKind::File));
        entries.collect()
    };
    let fades_in = |view_mode, before: &[&str], after: &[&str], phase| {
        let mut window = Window::showing(view_mode, named(before));
        window.change(move |shell| shell.browser.tab_mut().directory_collection_phase = phase);
        let files = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
        let after = named(after);
        window.begin(move |shell| shell.browser.tab_mut().entries = after.into());
        window.frame();
        let first = window.canvas.region(files);
        window.settle();
        first != window.canvas.region(files)
    };
    let (ready, reading) = (
        DirectoryCollectionPhase::Ready,
        DirectoryCollectionPhase::Discovering,
    );
    for view_mode in EVERY_VIEW {
        assert!(
            fades_in(view_mode, &["a", "b"], &["a", "b", "c"], ready),
            "{view_mode:?}"
        );
        assert!(fades_in(view_mode, &[], &["a"], ready), "{view_mode:?}");
        assert!(
            !fades_in(view_mode, &["a", "b"], &["a", "b", "c"], reading),
            "{view_mode:?}"
        );
    }
}

/// 复制、剪切以后图标上的角标淡进来，剪切的那一条慢慢变淡，不跳。哪种看法都一样。
#[test]
fn marks_of_what_waits_to_be_pasted_fade_in() {
    for view_mode in EVERY_VIEW {
        for operation in [FileClipboardOperation::Copy, FileClipboardOperation::Move] {
            let mut window = Window::showing(view_mode, vec![entry("a", FileKind::File)]);
            let files = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
            let plain = window.canvas.region(files);
            window.begin(move |shell| {
                let mut chosen = OperationTargets::default();
                chosen.push(&shell.browser.tab().entries, 0..1);
                let batch = ClipboardBatch::new(operation, chosen, FileAccess::Own);
                batch.prepare();
                shell.browser.clipboard_batch = Some(batch);
            });
            window.frame();
            window.frame();
            let on_the_way = window.canvas.region(files);
            window.settle();
            let marked = window.canvas.region(files);
            assert!(marked != plain, "{view_mode:?} {operation:?} 有角标");
            assert!(on_the_way != marked, "{view_mode:?} {operation:?} 淡进来");
        }
    }
}

/// 分栏里点了会在右边开一栏的都带箭头：文件夹和当文件夹用的压缩包；安装包、电子书点了不进去，没有。
#[test]
fn what_opens_as_a_column_has_an_arrow() {
    let names = ["bundle.zip", "photos.tar.gz", "book.epub", "notes.txt"];
    let mut entries = vec![entry("folder", FileKind::Directory)];
    entries.extend(names.map(|name| entry(name, FileKind::File)));
    let window = Window::showing(BrowserViewMode::Columns, entries.clone());
    let column = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    let middle = column.x + column.width / 2;
    let arrows = window
        .runtime
        .bounds_of::<tondo_ui::IconView>(MAIN_WINDOW)
        .into_iter()
        .filter(|icon| icon.x > middle && icon.x < column.x + column.width && icon.y >= column.y)
        .count();
    let opening = entries.iter().filter(|entry| entry.expands_as_directory());
    assert_eq!((arrows, opening.count()), (3, 3));
}

/// 分栏只有一栏时右边空着的那块也是这个文件夹：有它的菜单，点一下不丢选中的。
#[test]
fn the_space_beside_the_columns_belongs_to_the_folder() {
    let entries = vec![entry("a.txt", FileKind::File)];
    let mut window = Window::showing(BrowserViewMode::Columns, entries);
    let column = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    let first = (f64::from(column.x + 40), f64::from(column.y + 14));
    window.press(first, PointerButton::Primary);
    let chosen = Some(PathBuf::from("/files/a.txt"));
    assert_eq!(window.browser().tab().selected, chosen);

    window.press(window.blank_of(1), PointerButton::Primary);
    assert_eq!(window.browser().tab().selected, chosen);
    window.press(window.blank_of(1), PointerButton::Secondary);
    assert!(window.menu_is_open());
}

/// 开着几栏时，右边空着的那块是紧挨着它的最后一栏的：第一栏可能已经滚出去了，落在那里看不见。
#[test]
fn the_space_beside_the_columns_belongs_to_the_last_one() {
    let folder = entry("folder", FileKind::Directory);
    let mut window = Window::showing(BrowserViewMode::Columns, vec![folder.clone()]);
    let column = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    let first = (f64::from(column.x + 40), f64::from(column.y + 14));
    window.press(first, PointerButton::Primary);
    window.read(&folder, "inside");
    window.press(window.blank_of(2), PointerButton::Secondary);
    window.key(Key::Escape);

    // 从点过的那一栏的文件夹搜起。
    window.change(|shell| shell.dispatch(Message::SearchInputFocusChanged(true)));
    let search = window.browser().open_search().expect("筛选条出来了");
    let at_folder = LastSearchScope::Directory(folder.path().to_path_buf());
    assert_eq!(search.root.last_search_scope(), at_folder);
}

/// 从标签条拉下来的标签跟着指针走；停在右边松手，那一边开出它来。分着时两边各有一个标签也都有标签条；关掉一边的，
/// 那个窗格收掉，标签条也收起来。
#[test]
fn a_tab_pulled_to_the_side_splits_the_window_there() {
    let mut window = Window::showing(BrowserViewMode::List, vec![entry("a.txt", FileKind::File)]);
    window.change(|shell| {
        let other = BrowserTab::directory(7, PathBuf::from("/files"));
        shell.browser.pane_mut().tabs.push(other);
    });
    let strips = |window: &Window| {
        window
            .runtime
            .bounds_of::<ReorderRow<MainShell>>(MAIN_WINDOW)
    };
    let strip = strips(&window)[0];
    let (x, y) = (
        f64::from(strip.x + 40),
        f64::from(strip.y + strip.height / 2),
    );
    let side = (f64::from(SIZE.width - 60), f64::from(SIZE.height / 2));
    window.send(InputEvent::PointerMoved { x, y });
    let button = PointerButton::Primary;
    window.send(InputEvent::PointerPressed { x, y, button });
    window.send(InputEvent::PointerMoved {
        x: side.0,
        y: side.1,
    });
    assert!(window.browser().pulled_tab_landing().is_some(), "亮着右边");
    window.send(InputEvent::PointerReleased {
        x: side.0,
        y: side.1,
        button,
    });
    assert_eq!(window.browser().panes.len(), 2);
    assert_eq!(strips(&window).len(), 2, "两边各有一个标签");

    let right = strips(&window)[1];
    let close = window
        .runtime
        .bounds_of::<IconButton<MainShell>>(MAIN_WINDOW);
    let close = close
        .iter()
        .find(|button| right.contains(f64::from(button.x), f64::from(button.y)));
    let close = close.expect("现在这个标签带 ×");
    let middle = (
        f64::from(close.x + close.width / 2),
        f64::from(close.y + close.height / 2),
    );
    window.press(middle, button);
    let left: Vec<_> = window.browser().panes.iter().map(|pane| pane.id).collect();
    assert_eq!(left, [BrowserPaneId::PRIMARY], "收掉的是按了 × 的那边");
    assert!(strips(&window).is_empty());
}

/// 大图往下滚：状态机知道现在看得见的是后面那些，缩略图按它们读。
#[test]
fn scrolling_the_icon_grid_moves_what_is_shown() {
    let entries: Vec<_> = (0..500)
        .map(|index| entry(&format!("{index:03}.png"), FileKind::File))
        .collect();
    let mut window = Window::showing(BrowserViewMode::Icons, entries);
    let shown = |window: &Window| -> Range<usize> {
        let pane = window.browser().active_pane_id();
        let shown = window.browser().grid_items_shown(pane);
        match shown.expect("画过的网格报过看得见哪几格") {
            [shown] => shown.clone(),
            runs => panic!("没有展开着的，看得见的是连着的一段：{runs:?}"),
        }
    };
    let first = shown(&window);
    assert_eq!(first.start, 0);
    let (x, y) = window.blank_of(0);
    window.send(InputEvent::PointerMoved { x, y });
    window.send(InputEvent::Scroll {
        x,
        y,
        axis: Axis::Vertical,
        delta: ScrollDelta::Steps(30.0),
    });
    let scrolled = shown(&window);
    assert!(
        scrolled.start >= first.end,
        "滚了三十行：{first:?} 到 {scrolled:?}"
    );
}

/// 大图里文件夹就地展开：里面的排在它那一行后面，读缩略图的那几项里有它们；往右走一格一格走过这一行，才走到里面。
#[test]
fn a_folder_opens_in_place_in_the_icon_grid() {
    let folder = entry("folder", FileKind::Directory);
    let mut entries = vec![folder.clone()];
    entries.extend((0..500).map(|index| entry(&format!("{index:03}.png"), FileKind::File)));
    let mut window = Window::showing(BrowserViewMode::Icons, entries);
    let at = folder.path().to_path_buf();
    window.change(move |shell| {
        let pane = shell.browser.active_pane_id();
        shell.dispatch(Message::ListDirectoryToggled(pane, at));
    });
    window.read(&folder, "inside");

    let pane = window.browser().active_pane_id();
    let shown = window.browser().grid_items_shown(pane).expect("画过了");
    // 压平的一串里里面的紧跟着文件夹，看着它在这一行后面。
    let row = match shown {
        [folder, beside, inside, _] => {
            assert_eq!((folder.clone(), inside.clone()), (0..1, 1..2));
            1 + beside.len()
        }
        runs => panic!("{runs:?}"),
    };
    window.key(Key::Home);
    for _ in 1..row {
        window.key(Key::Right);
    }
    assert_eq!(window.chosen(), Some(format!("{:03}.png", row - 2)));
    window.key(Key::Right);
    assert_eq!(window.chosen().as_deref(), Some("inside"));
}

fn numbered(count: usize) -> Vec<DirectoryEntry> {
    (0..count)
        .map(|index| entry(&format!("{index:03}"), FileKind::File))
        .collect()
}

/// vim 方式：字母走的就是方向键走的那一步，大图里 j 是下一行、不是下一项。
#[test]
fn vim_letters_walk_like_the_arrows() {
    for view_mode in EVERY_VIEW {
        let mut arrows = Window::showing(view_mode, numbered(60));
        let mut letters = Window::showing(view_mode, numbered(60));
        letters.vim();
        for (letter, key) in [
            ("j", Key::Down),
            ("j", Key::Down),
            ("j", Key::Down),
            ("k", Key::Up),
            ("G", Key::End),
            ("k", Key::Up),
        ] {
            arrows.key(key);
            letters.type_letters(letter);
            assert_eq!(letters.chosen(), arrows.chosen(), "{view_mode:?} {letter}");
        }
        letters.type_letters("gg");
        assert_eq!(letters.chosen().as_deref(), Some("000"), "{view_mode:?}");
    }
}

/// v 以后走到哪选到哪，Esc 退出时选中的还在，再走又是一项。
#[test]
fn vim_v_selects_while_walking_until_escape() {
    let mut window = Window::showing(BrowserViewMode::List, numbered(60));
    window.vim();
    window.type_letters("jvjj");
    assert_eq!(window.browser().tab().selected_paths.len(), 3);
    window.key(Key::Escape);
    assert_eq!(window.browser().tab().selected_paths.len(), 3);
    window.type_letters("j");
    assert_eq!(window.browser().tab().selected_paths.len(), 1);
}

/// 鼠标侧键后退、前进；对话框开着时不走。
#[test]
fn the_side_buttons_go_back_and_forward() {
    let mut window = Window::showing(BrowserViewMode::List, vec![entry("a.txt", FileKind::File)]);
    window.change(|shell| {
        let before = HistoryEntry::Directory(PathBuf::from("/"));
        shell.browser.tab_mut().back_stack.push(before);
    });
    let trail = |window: &Window| {
        let tab = window.browser().tab();
        (tab.back_stack.len(), tab.forward_stack.len())
    };
    let list = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    let first = (f64::from(list.x + 40), f64::from(list.y + 40));

    window.press(first, PointerButton::Back);
    assert_eq!(trail(&window), (0, 1));
    window.press(first, PointerButton::Forward);
    assert_eq!(trail(&window), (1, 0));

    window.change(|shell| {
        let customize = ToolbarMessage::CustomizeRequested;
        shell.dispatch(Message::Toolbar(customize));
    });
    window.press(first, PointerButton::Back);
    assert_eq!(trail(&window), (1, 0));
}

/// 绑着快捷键的键在文件列表里也是快捷键：Ctrl+PageUp 换标签、Alt+回车看属性，不是翻页、打开。
#[test]
fn bound_keys_are_shortcuts_even_with_the_list_focused() {
    let entries = vec![
        entry("a.txt", FileKind::File),
        entry("b.txt", FileKind::File),
    ];
    let mut window = Window::showing(BrowserViewMode::List, entries);
    let first_tab = window.browser().tab().id;
    window.key(Key::Down);
    window.change(|shell| {
        let new_tab = ShortcutTarget::Builtin(ShortcutAction::NewTab);
        shell.dispatch(Message::Toolbar(ToolbarMessage::Pressed(new_tab)));
    });
    assert_ne!(window.browser().tab().id, first_tab);
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    window.held(ctrl, Key::PageUp);
    assert_eq!(window.browser().tab().id, first_tab);

    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    window.held(alt, Key::Enter);
    assert!(window.browser().open_with.is_none(), "没有拿它打开");
    assert_eq!(window.chosen().as_deref(), Some("a.txt"));
    window.held(alt, Key::Up);
    assert_eq!(window.browser().tab().back_stack.len(), 1, "去了上级");
}

/// 地址在编辑时再按编辑地址的快捷键：整条又选上，接着打的字把它换掉。
#[test]
fn editing_the_address_again_selects_it_whole() {
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    let edit = |window: &mut Window| {
        window.change(|shell| {
            let edit = ShortcutTarget::Builtin(ShortcutAction::FocusPathInput);
            shell.dispatch(Message::Toolbar(ToolbarMessage::Pressed(edit)));
        });
    };
    let typed = |window: &mut Window, text: &str| {
        window.send(InputEvent::Key(KeyInput {
            key: Key::Other,
            text: Some(text.to_owned()),
            modifiers: Modifiers::default(),
        }));
        let editing = window.browser().address_editing.as_ref();
        editing.expect("还在编辑").session.draft.clone()
    };
    edit(&mut window);
    assert_eq!(typed(&mut window, "/usr"), "/usr");
    assert_eq!(typed(&mut window, "/lib"), "/usr/lib");
    edit(&mut window);
    assert_eq!(typed(&mut window, "/etc"), "/etc");
}

/// 详细列表里右键展开文件夹、再按走进去；左键走回文件夹、再按收起来。
#[test]
fn left_and_right_open_and_close_folders_in_the_list() {
    let folder = entry("folder", FileKind::Directory);
    let mut window = Window::showing(BrowserViewMode::List, vec![folder.clone()]);
    window.key(Key::Down);
    let open = |window: &Window| {
        let open = &window.browser().tab().expanded_directories;
        open.contains_key(folder.path())
    };
    window.key(Key::Right);
    window.read(&folder, "inside");
    for (key, chosen, is_open) in [
        (Key::Right, "inside", true),
        (Key::Left, "folder", true),
        (Key::Left, "folder", false),
    ] {
        window.key(key);
        assert_eq!(window.chosen().as_deref(), Some(chosen), "{key:?}");
        assert_eq!(open(&window), is_open, "{key:?}");
    }
}

/// 分屏中间的线拖着改两边多宽：拖着就跟着变，松手以后还是那样。
#[test]
fn dragging_the_line_between_split_panes_resizes_them() {
    let mut window = Window::showing(BrowserViewMode::List, vec![entry("a", FileKind::File)]);
    window.change(|shell| {
        let _runtime = shell.executor.enter();
        drop(shell.browser.invoke_shortcut(ShortcutAction::ToggleSplit));
    });
    let panes = |window: &Window| {
        let [first, second] = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[..] else {
            panic!("分成两个窗格");
        };
        (first, second)
    };
    let (first, second) = panes(&window);
    assert!((first.width - second.width).abs() <= 2, "先对半分");
    let line = f64::from(first.x + first.width + second.x) / 2.0;
    let y = f64::from(first.y + first.height / 2);

    window.send(InputEvent::PointerMoved { x: line, y });
    window.send(InputEvent::PointerPressed {
        x: line,
        y,
        button: PointerButton::Primary,
    });
    window.send(InputEvent::PointerMoved { x: line + 150.0, y });
    let (dragged, _) = panes(&window);
    assert!((dragged.width - first.width - 150).abs() <= 2, "跟着指针");
    window.send(InputEvent::PointerReleased {
        x: line + 150.0,
        y,
        button: PointerButton::Primary,
    });
    assert_eq!(panes(&window).0, dragged);
}

/// 开关侧栏、停靠栏、分屏：文件区一帧一帧地让开、占回来，不一下跳到位；还是原来那个列表，滚到的地方都在。终端也是这么开关的，
/// 这里不真开一个 shell。
#[test]
fn panels_come_and_go_without_a_jump_or_losing_the_place() {
    let entries: Vec<_> = (0..500)
        .map(|index| entry(&format!("{index:03}.png"), FileKind::File))
        .collect();
    let mut window = Window::showing(BrowserViewMode::Icons, entries);
    let (x, y) = window.blank_of(0);
    window.send(InputEvent::PointerMoved { x, y });
    window.send(InputEvent::Scroll {
        x,
        y,
        axis: Axis::Vertical,
        delta: ScrollDelta::Steps(30.0),
    });
    let size = |window: &Window| {
        let files = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
        files.width + files.height
    };
    let first = window.browser().active_pane_id();
    for action in [
        ShortcutAction::ToggleSidebar,
        ShortcutAction::ToggleSidebar,
        ShortcutAction::ToggleRightDock,
        ShortcutAction::ToggleRightDock,
        ShortcutAction::ToggleSplit,
    ] {
        let toggled = action.clone();
        window.begin(move |shell| {
            let _runtime = shell.executor.enter();
            drop(shell.browser.invoke_shortcut(toggled));
        });
        let mut sizes = vec![size(&window)];
        for _ in 0..40 {
            window.frame();
            sizes.push(size(&window));
        }
        let whole = (sizes[40] - sizes[0]).abs();
        assert!(whole > 100, "{action:?}：{sizes:?}");
        let jump = |pair: &[i32]| (pair[1] - pair[0]).abs();
        let farthest = sizes.windows(2).map(jump).max();
        assert!(farthest < Some(whole / 3), "{action:?}：{sizes:?}");
        let shown = window.browser().grid_items_shown(first).expect("画过");
        assert!(shown[0].start > 0, "{action:?}：滚到的地方没了");
    }
}

fn searching() -> SearchWorkspaceState {
    let folder = PathBuf::from("/files");
    let home = PathBuf::from("/home/test");
    SearchWorkspaceState::new(folder, home, None, SearchWorkspaceSessionId(1))
}

/// 光标在搜索框里按 ↓：键盘到结果上，选着头一个，接着走就是下一个；左右还是挪光标。在搜索框里按一次 Esc 就退出搜索。
#[test]
fn down_from_the_search_box_enters_the_results_and_escape_leaves_the_search() {
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    let moved = |window: &mut Window, step| {
        window.change(move |shell| {
            shell.perform(UiRequest::MoveInFiles(SelectionMove::cursor(step)));
        });
    };
    window.change(|shell| {
        shell.browser.tab_mut().location = BrowserLocation::Search(Box::new(searching()));
        shell.perform(UiRequest::FocusSearch);
    });
    moved(&mut window, MoveStep::Down);
    assert!(window.runtime.app().search_focused, "没有结果可去");
    window.change(|shell| {
        let found = vec![
            entry("a.txt", FileKind::File),
            entry("b.txt", FileKind::File),
        ];
        shell.browser.tab_mut().entries = found.into();
    });
    moved(&mut window, MoveStep::Right);
    assert_eq!(window.chosen(), None);
    moved(&mut window, MoveStep::Down);
    assert_eq!(window.chosen().as_deref(), Some("a.txt"));
    window.key(Key::Down);
    assert_eq!(window.chosen().as_deref(), Some("b.txt"));

    window.change(|shell| shell.perform(UiRequest::FocusSearch));
    window.key(Key::Escape);
    assert!(window.browser().active_search().is_none());
}

/// 工具栏里没有搜索框时临时叫出来的：收回去以后不留在树里，按键回到文件上。
#[test]
fn a_called_out_search_box_hands_the_keys_back_to_the_files_when_it_is_put_away() {
    let found = vec![
        entry("a.txt", FileKind::File),
        entry("b.txt", FileKind::File),
    ];
    let mut user_config = crate::config::default_user_config();
    user_config.toolbars =
        crate::toolbar::ToolbarLayout::from_storage_names([&[], &[]], [&[], &[]]).0;
    let mut window = Window::of(shell_with(user_config), BrowserViewMode::List, found);
    let boxes = |window: &Window| {
        let inputs = window
            .runtime
            .bounds_of::<TextInput<MainShell>>(MAIN_WINDOW);
        inputs.len()
    };
    assert_eq!(boxes(&window), 0);
    window.change(|shell| {
        let search = ShortcutTarget::Builtin(ShortcutAction::Search);
        shell.dispatch(Message::Toolbar(ToolbarMessage::Pressed(search)));
        shell.perform(UiRequest::FocusSearch);
    });
    assert_eq!(boxes(&window), 1);
    assert!(window.runtime.app().search_focused);
    window.key(Key::Escape);
    assert_eq!(boxes(&window), 0);
    assert!(!window.runtime.app().search_focused);
    window.key(Key::Down);
    assert_eq!(window.chosen().as_deref(), Some("a.txt"));
}

/// 里面只有隐藏的：不说空，说有几个，旁边一按就显示出来。哪种看法都一样。
#[test]
fn a_folder_of_hidden_files_offers_to_show_them() {
    let root = tempfile::tempdir().expect("临时目录");
    for name in [".a", ".b"] {
        std::fs::write(root.path().join(name), "").expect("写文件");
    }
    for view_mode in EVERY_VIEW {
        let mut window = Window::showing(view_mode, Vec::new());
        window.open_folder(root.path().into());
        window.work_until(|browser| {
            let tab = browser.tab();
            let listed = tab.listing_source.as_ref();
            listed.is_some_and(|listed| listed.hidden_entries == 2)
                && !tab.directory_collection_phase.is_discovering()
        });
        window.settle();
        let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
        let mut offers = tree.nodes.iter().filter(|(_, node)| {
            node.role() == Role::Button && node.label() == Some("Show Hidden Files")
        });
        let (_, show) = offers.next().unwrap_or_else(|| panic!("{view_mode:?}"));
        let show = show.bounds().expect("画着");
        window.press((show.x0 + 5.0, show.y0 + 5.0), PointerButton::Primary);
        window.work_until(|browser| browser.tab().entries.len() == 2);
    }
}

/// 分栏里点开的那一栏也是：只有隐藏的不说空。
#[test]
fn an_opened_column_of_hidden_files_says_how_many() {
    let root = tempfile::tempdir().expect("临时目录");
    let inside = root.path().join("dots");
    std::fs::create_dir(&inside).expect("建文件夹");
    for name in [".a", ".b"] {
        std::fs::write(inside.join(name), "").expect("写文件");
    }
    let mut window = Window::showing(BrowserViewMode::Columns, Vec::new());
    window.open_folder(root.path().into());
    window.work_until(|browser| browser.tab().entries.len() == 1);
    window.settle();
    window.key(Key::Down);
    window.work_until(|browser| {
        let opened = browser.tab().expanded_directories.values().next();
        opened.is_some_and(|opened| matches!(opened.status, ExpandedDirectoryStatus::Loaded))
    });
    window.settle();
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let says = |words: &str| (tree.nodes.iter()).any(|(_, node)| node.label() == Some(words));
    assert!(says("2 hidden items here"));
    assert!(!says("This folder is empty"));
}

/// 没权限进的文件夹：那一问点了取消，原地还有一个按钮进得去。
#[test]
fn a_folder_without_permission_keeps_a_way_in() {
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    window.change(|shell| {
        let tab = shell.browser.tab_mut();
        tab.read_failure = Some(LocationReadFailure {
            location: tab.location.key(),
            reason: ReadFailureReason::PermissionDenied,
        });
    });
    window.settle();
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let buttons = tree.nodes.iter();
    let mut ways = buttons.filter(|(_, node)| {
        node.role() == Role::Button && node.label() == Some("Open as Administrator")
    });
    assert!(ways.next().is_some());
}

/// 没搜到时给的下一步只有还没做的：已经在搜整个主目录、没筛过的不给。还在搜的时候都不给。
#[test]
fn an_empty_search_only_offers_steps_that_would_widen_it() {
    let mut search = searching();
    assert!(next_steps(&search).is_empty(), "还没搜");
    let query = file_search::SearchQuery {
        query_id: 1,
        terms: "report".to_owned(),
        text_scope: file_search::SearchTextScope::NameAndContent,
        match_mode: file_search::SearchMatchMode::Plain,
        scope: file_search::SearchScope::Directory(PathBuf::from("/files")),
        recursive: true,
        filters: Default::default(),
        order: file_search::SearchOrder::Relevance,
        limit: 1,
        cursor: None,
    };
    let _ = search.begin_indexed_query(query);
    assert!(next_steps(&search).is_empty(), "还在搜");
    search.window.is_loading = false;
    assert_eq!(next_steps(&search).len(), 1);
    search
        .filters
        .select_size_preset(crate::model::SearchSizePreset::Custom);
    assert_eq!(next_steps(&search).len(), 2);
    assert!(search.root.select_scope(SearchDirectoryScope::Home));
    assert_eq!(next_steps(&search).len(), 1);
    search.filters = Default::default();
    assert!(next_steps(&search).is_empty());
}

/// 指针没动、换了视图：和本来就是这种视图、指针刚挪过来时画的一样，悬停的底不留在旧地方，也不会没有。
#[test]
fn switching_views_under_a_resting_pointer_hovers_what_is_under_it_now() {
    // 文件夹没有内容要读：画廊里不转圈，画完就不再变。
    let folders = ["a", "b"].map(|name| entry(name, FileKind::Directory));
    let resting = |mode, y| {
        let mut window = Window::showing(mode, folders.to_vec());
        window.send(InputEvent::PointerMoved { x: 262.0, y });
        window
    };
    for (from, to) in EVERY_VIEW
        .into_iter()
        .flat_map(|from| EVERY_VIEW.map(|to| (from, to)))
    {
        // 换了视图以后还是第一项、换成了第二项。
        for y in [104.0, 138.0] {
            let mut switched = resting(from, y);
            switched.change(move |shell| shell.browser.tab_mut().choose_view_mode(to));
            switched.settle();
            let same = pixels(&switched.canvas) == pixels(&resting(to, y).canvas);
            assert!(same, "{from:?} -> {to:?}, {y}");
        }
    }
}

fn pixels(canvas: &Canvas) -> Vec<[u8; 4]> {
    let places = (0..SIZE.height).flat_map(|y| (0..SIZE.width).map(move |x| (x, y)));
    places.map(|(x, y)| canvas.rgba_at(x, y)).collect()
}

/// 分屏时筛选条管的是它自己那一边：正用着的是另一边、那边又没在搜索，点它也照样开出菜单，选了改的是这一边。
#[test]
fn a_filter_bar_works_on_its_own_side_of_the_split() {
    let mut window = Window::showing(BrowserViewMode::List, vec![entry("a.txt", FileKind::File)]);
    window.change(|shell| {
        shell.dispatch(Message::SearchInputFocusChanged(true));
        shell.dispatch(Message::SearchInputFocusChanged(false));
        drop(shell.browser.invoke_shortcut(ShortcutAction::ToggleSplit));
    });
    let searching = |window: &Window, pane| window.browser().pane_tab(pane).open_search().is_some();
    let (left, right) = (window.browser().panes[0].id, window.browser().panes[1].id);
    assert_eq!(window.browser().active_pane_id(), right);
    assert_eq!(
        (searching(&window, left), searching(&window, right)),
        (true, false)
    );

    let types = window.runtime.accessibility_tree(MAIN_WINDOW).nodes;
    let types = types
        .iter()
        .find(|(_, node)| node.has_popup().is_some() && node.label() == Some(&tr!("All types")))
        .and_then(|(_, node)| node.bounds())
        .expect("有筛类型的");
    window.press((types.x0 + 8.0, types.y0 + 8.0), PointerButton::Primary);
    assert!(window.menu_is_open());
    window.key(Key::Down);
    window.key(Key::Enter);

    let filters = &window
        .browser()
        .pane_tab(left)
        .open_search()
        .unwrap()
        .filters;
    assert_eq!(filters.selected_entry_types.len(), 1);
    assert_eq!(window.browser().active_pane_id(), left);
}

/// 已经选中了再点一下名字就改名，三种看法一样：框盖在名字上，选中的是不带扩展名的那段，撞了名下面写着为什么。
#[test]
fn pressing_a_chosen_name_again_renames_it_in_every_view() {
    let folder = tempfile::tempdir().unwrap();
    let names = ["first.txt", "second.txt"];
    for name in names {
        std::fs::write(folder.path().join(name), "").unwrap();
    }
    for view_mode in [
        BrowserViewMode::List,
        BrowserViewMode::Icons,
        BrowserViewMode::Columns,
    ] {
        let mut window = Window::showing(view_mode, Vec::new());
        window.open_folder(folder.path().to_path_buf());
        window.work_until(|browser| browser.tab().entries.len() == names.len());
        window.settle();
        let name = |window: &Window, index: usize| {
            let names = window.runtime.bounds_of::<InPlace<MainShell>>(MAIN_WINDOW);
            let name = names[index];
            (f64::from(name.x + 8), f64::from(name.y + name.height / 2))
        };
        // 按下的时间照真的钟算，等过双击的间隔也得真等。
        let wait = |window: &mut Window| {
            std::thread::sleep(Duration::from_millis(500));
            window.now = window.now.max(Instant::now());
            window.settle();
            // 开始改名时要的焦点是派出去再回来的。
            window.runtime.app().executor.block_on(async {
                tokio::time::sleep(Duration::from_millis(20)).await;
            });
            window.woken();
            window.settle();
        };
        let second = name(&window, 1);
        window.press(second, PointerButton::Primary);
        wait(&mut window);
        assert_eq!(window.chosen().as_deref(), Some("second.txt"));
        assert!(window.browser().renaming.is_none(), "{view_mode:?}");
        window.press(second, PointerButton::Primary);
        wait(&mut window);
        let renaming = window.browser().renaming.as_deref();
        assert_eq!(renaming, Some(folder.path().join("second.txt").as_path()));

        // 工具栏上的搜索框是第一个，改名框浮在最上面。
        let boxes = |window: &Window| {
            window
                .runtime
                .bounds_of::<TextInput<MainShell>>(MAIN_WINDOW)
        };
        let field = *boxes(&window).last().unwrap();
        assert!(field.contains(second.0, second.1), "{view_mode:?}");

        for typed in ["f", "i", "r", "s", "t"] {
            window.send(InputEvent::Key(KeyInput {
                key: Key::Other,
                text: Some(typed.into()),
                modifiers: Modifiers::default(),
            }));
        }
        assert_eq!(window.browser().rename_input, "first.txt", "{view_mode:?}");
        assert!(window.browser().rename_hint().is_some());
        window.key(Key::Enter);
        assert!(window.browser().renaming.is_some(), "撞了名，还开着");
        window.key(Key::Escape);
        assert!(window.browser().renaming.is_none());
        assert_eq!(boxes(&window).len(), 1, "框淡掉了");
    }
}

/// 图标视图的名字最多三行，每格一样高：再长也不出自己那一格，不压到下一行的图标。
#[test]
fn a_long_name_stays_inside_its_cell_in_the_icon_grid() {
    let long = "一个特别特别长的文件名 with some words in it ".repeat(4) + ".tar.gz";
    let names = [long.as_str(), "short.txt"];
    let entries: Vec<_> = names.map(|name| entry(name, FileKind::File)).into();
    for scale in [1.0_f64, 1.25, 1.5, 1.75, 2.0] {
        let mut window = Window::showing(BrowserViewMode::Icons, entries.clone());
        window.runtime.configure(MAIN_WINDOW, SIZE, scale);
        window.settle();
        let names = window.runtime.bounds_of::<InPlace<MainShell>>(MAIN_WINDOW);
        let [long, short] = names[..] else {
            panic!("两个名字")
        };
        assert_eq!(long.y, short.y, "名字从同一条线上开始");
        let line = short.height;
        assert!(long.height >= 3 * line - 2, "{long:?} {short:?}");
        // 三行正文，加上格子下面留的边。
        let room = ((3.0 * 19.0 + 10.0) * scale).round() as i32;
        assert!(long.height <= room, "{long:?} 在 {scale} 倍下");
    }
}
