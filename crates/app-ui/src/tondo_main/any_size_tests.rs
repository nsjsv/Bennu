//! 窗口多大由桌面定：平铺的桌面会把它挤成一条，刚摆出来时还可能更小。不管多大，主窗口都要排得下来、画得出来。

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::{Application, Canvas, Key, PointerButton, Size};
use tondo_ui::{MenuButton, MAIN_WINDOW};

use super::test_window::Window;
use super::MainShell;
use crate::model::BrowserViewMode;
use crate::shortcuts::ShortcutAction;

const LENGTHS: [u32; 5] = [1, 21, 90, 260, 700];

fn entries() -> Vec<DirectoryEntry> {
    let entry = |number: usize| {
        let kind = match number % 3 {
            0 => FileKind::Directory,
            _ => FileKind::File,
        };
        let path = format!("/files/{number}.txt").into();
        DirectoryEntry::new(path, kind, EntryMetadata::default(), false)
    };
    (0..60).map(entry).collect()
}

fn press(shell: &mut MainShell, action: ShortcutAction) {
    let _runtime = shell.executor.enter();
    drop(shell.browser.invoke_shortcut(action));
}

/// 弹出的面一个像素都没有的话，合成器当成用错了协议，直接断开连接。
fn popups_have_a_size(window: &Window) {
    for popup in window.runtime.popups(MAIN_WINDOW) {
        assert!(popup.body.width > 0 && popup.body.height > 0, "{popup:?}");
    }
}

fn at_every_size(mut window: Window) {
    let sizes = LENGTHS
        .into_iter()
        .flat_map(|length| [(length, 900), (1400, length), (length, length)]);
    for (width, height) in sizes {
        window
            .runtime
            .configure(MAIN_WINDOW, Size { width, height }, 1.5);
        window.canvas = Canvas::new(width, height);
        for _ in 0..4 {
            window.frame();
        }
        let middle = (f64::from(width) / 2.0, f64::from(height) / 2.0);
        window.press(middle, PointerButton::Primary);
        window.press(middle, PointerButton::Secondary);
        popups_have_a_size(&window);
        window.key(Key::Escape);
        for button in window
            .runtime
            .bounds_of::<MenuButton<MainShell>>(MAIN_WINDOW)
        {
            let inside = (f64::from(button.x) + 1.0, f64::from(button.y) + 1.0);
            window.press(inside, PointerButton::Primary);
            popups_have_a_size(&window);
            window.key(Key::Escape);
        }
        window.change(|shell| press(shell, ShortcutAction::SelectAll));
    }
}

#[test]
fn the_main_window_lays_out_at_any_size() {
    for view_mode in [
        BrowserViewMode::List,
        BrowserViewMode::Icons,
        BrowserViewMode::Columns,
    ] {
        for panels in [
            [].as_slice(),
            &[ShortcutAction::ToggleSplit],
            &[ShortcutAction::ToggleRightDock],
            &[
                ShortcutAction::ToggleRightDock,
                ShortcutAction::ToggleSplit,
                ShortcutAction::Search,
            ],
        ] {
            let mut window = Window::showing(view_mode, entries());
            window.change(move |shell| {
                for action in panels {
                    press(shell, *action);
                }
            });
            at_every_size(window);
        }
    }
}
