//! 右键菜单多了最上面那排横按钮，打开和扫过去要多久：没有按钮、默认四个、能放的全放上去比。

use std::time::{Duration, Instant};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::{Application, Canvas, Damage, FrameContext, InputEvent, Key, PointerButton, Size};
use tondo_ui::{List, MAIN_WINDOW};

use super::test_window::Window;
use super::MainShell;
use crate::model::{
    BrowserViewMode, ContextMenuSettingsPage, DirectoryEntrySnapshot, MenuButtons, Message,
};
use crate::shortcuts::ShortcutAction;

const ROUNDS: usize = 15;
const FILES: usize = 100_000;

/// 画一帧弹出面，用了多久。
fn popup_frame(window: &mut Window, canvas: &mut Canvas) -> Duration {
    let popup = window.runtime.popups(MAIN_WINDOW)[0].id;
    let at = Instant::now();
    let context = FrameContext {
        now: window.now,
        previous_frame: Duration::ZERO,
    };
    let damage = &mut Damage::default();
    window
        .runtime
        .paint(MAIN_WINDOW, context, &mut window.canvas, damage);
    let damage = &mut Damage::default();
    window
        .runtime
        .paint_popup(MAIN_WINDOW, popup, canvas, damage);
    window.now += Duration::from_millis(16);
    at.elapsed()
}

/// 十万个文件全选着，缩放 2。只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui --bins a_menu_with_buttons_opens_as_fast -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn a_menu_with_buttons_opens_as_fast() {
    let entries = (0..FILES)
        .map(|index| {
            let path = format!("/files/file-{index:06}.txt").into();
            DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
                .with_discovery_index(index)
        })
        .collect::<DirectoryEntrySnapshot>();
    let mut window = Window::showing(BrowserViewMode::List, entries);
    let size = Size {
        width: 2560,
        height: 1440,
    };
    window.runtime.configure(MAIN_WINDOW, size, 2.0);
    window.canvas = Canvas::new(size.width, size.height);
    window.settle();
    window.change(|shell| drop(shell.browser.invoke_shortcut(ShortcutAction::SelectAll)));
    let list = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    let x = f64::from(list.x + 200);
    let y = f64::from(list.y + 300);
    let four = MenuButtons::for_entries();
    let none = MenuButtons::from_config_values(&[]);
    let preferences = &window.browser().user_config().context_menus;
    let every = preferences.file_entry.entries.iter();
    let every = every
        .map(|entry| entry.item)
        .filter(|item| item.can_be_a_button())
        .fold(four.clone(), |buttons, item| buttons.with(item, usize::MAX));
    for (name, buttons) in [("没有按钮", none), ("四个按钮", four), ("全放上去", every)]
    {
        window.run(Message::ContextMenuButtonsChanged {
            page: ContextMenuSettingsPage::FileEntry,
            buttons,
        });
        let mut taken = [const { Vec::new() }; 4];
        for _ in 0..ROUNDS {
            let at = Instant::now();
            let button = PointerButton::Secondary;
            window.input(InputEvent::PointerMoved { x, y });
            window.input(InputEvent::PointerPressed { x, y, button });
            window.input(InputEvent::PointerReleased { x, y, button });
            taken[0].push(at.elapsed());
            let at = Instant::now();
            window.frame();
            let popup = window.runtime.popups(MAIN_WINDOW)[0].clone();
            let mut canvas = Canvas::new(popup.size.width, popup.size.height);
            popup_frame(&mut window, &mut canvas);
            taken[1].push(at.elapsed());
            let opening = (0..30).map(|_| popup_frame(&mut window, &mut canvas));
            taken[2].push(opening.max().expect("画了三十帧"));

            // 沿着最上面一行从左扫到右，每 8 像素一帧。
            let surface = Some(popup.id);
            window.input(InputEvent::PointerLeft);
            window.input(InputEvent::PointerSurface(surface));
            let mut slowest = Duration::ZERO;
            for step in 1..popup.body.width / 16 {
                let at = Instant::now();
                window.input(InputEvent::PointerMoved {
                    x: f64::from(popup.body.x + step * 16),
                    y: f64::from(popup.body.y + 50),
                });
                let input = at.elapsed();
                slowest = slowest.max(input + popup_frame(&mut window, &mut canvas));
            }
            taken[3].push(slowest);
            window.input(InputEvent::PointerLeft);
            window.input(InputEvent::PointerSurface(None));
            window.key(Key::Escape);
            window.settle();
        }
        let [press, first, opening, sweep] = taken.map(|mut taken| {
            taken.sort();
            taken[ROUNDS / 2]
        });
        println!("{name}：右键 {press:.2?}，头一帧 {first:.2?}，打开的动画最慢 {opening:.2?}，扫过去最慢 {sweep:.2?}");
    }
}
