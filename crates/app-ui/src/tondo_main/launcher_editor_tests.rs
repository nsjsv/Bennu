use desktop_linux::{Launcher, LauncherList};
use file_core::DirectoryEntry;
use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, PointerButton};
use tondo_ui::{TextInput, MAIN_WINDOW};

use super::*;
use crate::model::BrowserViewMode;
use crate::tondo_main::test_window::Window;

/// 每一样都有的启动器。
pub(in crate::tondo_main) fn editing(page: LauncherPage) -> LauncherEditing {
    let text = "[Desktop Entry]\nType=Application\nName=Editor\nGenericName=Text Editor\n\
                Comment=Write and change text\nExec=env LANG=C editor %U\n\
                Categories=Office;Utility;Qt;\nKeywords=note;text;write;\n\
                MimeType=text/plain;text/markdown;application/json;\nTerminal=true\n\
                StartupNotify=true\nVersion=1.5\nX-Full-Name=Text Editor\nActions=new;\n\
                [Desktop Action new]\nName=New Window\nExec=editor --new\n";
    let launcher = Launcher::read(text, None).unwrap();
    let mut editing = LauncherEditing::new(
        "/usr/share/applications/editor.desktop".into(),
        "/home/demo/.local/share/applications/editor.desktop".into(),
        launcher,
    );
    editing.page = page;
    editing
}

fn opened(page: LauncherPage) -> Window {
    let entries: Vec<DirectoryEntry> = Vec::new();
    let mut window = Window::showing(BrowserViewMode::List, entries);
    window.change(move |shell| shell.browser.launcher_editing = Some(editing(page)));
    window
}

/// 打了字的框里按回车是加一块，不是存了关掉；空着按退格去掉最后一块。
#[test]
fn enter_adds_the_word_and_backspace_takes_back_the_last_one() {
    let mut window = opened(LauncherPage::Common);
    // 关键词在页的下半截：窗口高到不用滚。
    let tall = tondo::Size {
        height: 2000,
        ..crate::tondo_main::test_window::SIZE
    };
    window.runtime.configure(MAIN_WINDOW, tall, 1.0);
    window.canvas = tondo::Canvas::new(tall.width, tall.height);
    window.settle();
    // 对话框里从上往下第八个框是关键词。
    let inputs = window
        .runtime
        .bounds_of::<TextInput<MainShell>>(MAIN_WINDOW);
    let words = inputs[7];
    let middle = (words.x + words.width / 2, words.y + words.height / 2);
    window.press((middle.0.into(), middle.1.into()), PointerButton::Primary);
    window.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("pad".to_owned()),
        modifiers: Modifiers::default(),
    }));
    let keywords = |window: &Window| {
        let editing = window.browser().launcher_editing.as_ref();
        editing.expect("还开着").launcher[LauncherList::Keywords].join(" ")
    };
    window.key(Key::Enter);
    assert_eq!(keywords(&window), "note text write pad");
    window.key(Key::Backspace);
    window.key(Key::Backspace);
    assert_eq!(keywords(&window), "note text");
}

/// 调样子用：两页、换页中途、出错各画一张，存到 `TONDO_SHOTS` 指的目录。
#[test]
#[ignore = "调样子时手动跑"]
fn launcher_shots() {
    let dir = crate::tondo_windows::test_window::shots_dir();
    let shot = |window: &Window, name: &str| {
        crate::tondo_windows::test_window::save(
            &window.canvas,
            &dir.join(format!("launcher-{name}.png")),
        );
    };
    let mut window = opened(LauncherPage::Common);
    shot(&window, "1-common");
    window.begin(|shell| {
        let page = LauncherMessage::PageChosen(LauncherPage::Advanced);
        shell.dispatch(Message::Launcher(page));
    });
    for _ in 0..8 {
        window.frame();
    }
    shot(&window, "2-turning");
    window.settle();
    shot(&window, "3-advanced");
    window.change(|shell| {
        shell.dispatch(edited(LauncherEdit::ShortcutAdded));
    });
    window.settle();
    shot(&window, "4-missing-name");
}
