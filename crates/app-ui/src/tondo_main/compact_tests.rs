use std::ops::Range;
use std::path::Path;

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::{Axis, InputEvent, Key, ScrollDelta};

use crate::model::{BrowserViewMode, Message};
use crate::tondo_main::test_window::Window;

fn entry(name: &str, kind: FileKind) -> DirectoryEntry {
    let path = Path::new("/files").join(name);
    DirectoryEntry::new(path, kind, EntryMetadata::default(), false)
}

fn numbered(count: usize) -> Vec<DirectoryEntry> {
    (0..count)
        .map(|index| entry(&format!("{index:04}"), FileKind::File))
        .collect()
}

fn shown(window: &Window) -> Range<usize> {
    let pane = window.browser().active_pane_id();
    match window.browser().grid_items_shown(pane) {
        Some([shown]) => shown.clone(),
        other => panic!("看得见的是连着的一段：{other:?}"),
    }
}

/// 竖着转滚轮就往右走：状态机知道现在看得见的是后面那些，缩略图按它们读。
#[test]
fn an_ordinary_wheel_moves_on_to_later_columns() {
    let mut window = Window::showing(BrowserViewMode::Compact, numbered(3000));
    let first = shown(&window);
    assert_eq!(first.start, 0);
    assert!(first.len() > 100, "一屏好几列：{first:?}");
    let (x, y) = window.blank_of(0);
    window.send(InputEvent::PointerMoved { x, y });
    window.send(InputEvent::Scroll {
        x,
        y,
        axis: Axis::Vertical,
        delta: ScrollDelta::Steps(30.0),
    });
    let scrolled = shown(&window);
    assert!(scrolled.start >= first.end, "{first:?} 到 {scrolled:?}");
}

/// 上下键在一列里走，左右键换一列、还在同一行。
#[test]
fn sideways_steps_a_whole_column_and_comes_back() {
    let mut window = Window::showing(BrowserViewMode::Compact, numbered(3000));
    window.key(Key::Home);
    window.key(Key::Down);
    assert_eq!(window.chosen().as_deref(), Some("0001"));
    window.key(Key::Right);
    let across: usize = window.chosen().expect("选着").parse().expect("数字");
    assert!(across > 10, "跨过了一整列：{across}");
    window.key(Key::Left);
    assert_eq!(window.chosen().as_deref(), Some("0001"));
}

/// 就地展开的接在文件夹下面；换成列表再换回来，展开的、选中的都还在。
#[test]
fn an_open_folder_keeps_what_is_inside_right_below_it() {
    let folder = entry("folder", FileKind::Directory);
    let mut entries = vec![folder.clone()];
    entries.extend(numbered(40));
    let mut window = Window::showing(BrowserViewMode::Compact, entries);
    let at = folder.path().to_path_buf();
    window.change(move |shell| {
        let pane = shell.browser.active_pane_id();
        shell.dispatch(Message::ListDirectoryToggled(pane, at));
    });
    window.read(&folder, "inside");
    window.key(Key::Home);
    window.key(Key::Down);
    assert_eq!(window.chosen().as_deref(), Some("inside"));
    for view_mode in [BrowserViewMode::List, BrowserViewMode::Compact] {
        window.change(move |shell| shell.browser.tab_mut().choose_view_mode(view_mode));
        assert_eq!(window.chosen().as_deref(), Some("inside"));
        assert_eq!(window.browser().tab().expanded_directories.len(), 1);
    }
}
