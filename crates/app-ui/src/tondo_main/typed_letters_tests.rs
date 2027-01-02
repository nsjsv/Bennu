//! 直接打字跳转时文件区底下浮出来的那一小块说什么。

use std::path::Path;
use std::time::Duration;

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::Application;
use tondo_ui::MAIN_WINDOW;

use crate::model::{BrowserViewMode, Message};
use crate::tondo_main::test_window::{Window, EVERY_VIEW};

fn window(view_mode: BrowserViewMode) -> Window {
    let entries = ["alpha.txt", "Report.pdf", "下载.zip"].map(|name| {
        let path = Path::new("/files").join(name);
        DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
    });
    Window::showing(view_mode, entries.to_vec())
}

/// 窗口里有没有哪一块字正好写着 `words`。
fn says(window: &mut Window, words: &str) -> bool {
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    (tree.nodes.iter()).any(|(_, node)| node.label().or(node.value()) == Some(words))
}

/// 打的字、跳到的那个名字剩下的一截；拼音另写一遍打的；没有这样开头的直说。停下不打了就没了。
#[test]
fn typing_over_the_files_says_what_was_typed_and_where_it_landed() {
    for view_mode in EVERY_VIEW {
        let mut window = window(view_mode);
        window.type_letters("rep");
        window.settle();
        assert!(
            says(&mut window, "Rep") && says(&mut window, "ort.pdf"),
            "{view_mode:?}"
        );
        window.type_letters("x");
        window.settle();
        assert!(says(&mut window, "repx"), "{view_mode:?}");
        assert!(
            says(&mut window, &tr!("Nothing starts with this")),
            "{view_mode:?}"
        );

        std::thread::sleep(file_core::type_ahead::RESET_AFTER + Duration::from_millis(50));
        window.run(Message::LetterInputDeadlinePassed);
        window.settle();
        assert!(!says(&mut window, "repx"), "{view_mode:?}");
    }
    let mut window = window(BrowserViewMode::List);
    window.type_letters("xz");
    window.settle();
    assert!(says(&mut window, "xz") && says(&mut window, "下载"));
}

/// 窗口底下正浮着一句话时（撤销、出错了），打字那一小块让到它上面；同一个字母连打只写一个。
#[test]
fn the_typed_letters_make_way_for_the_sentence_below() {
    for view_mode in EVERY_VIEW {
        let mut window = window(view_mode);
        window.change(|shell| shell.browser.show_global_error("没有权限"));
        window.type_letters("rr");
        window.settle();
        let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
        let place = |words: &str| {
            let said = |node: &tondo::accesskit::Node| {
                let words_of = node.label().or(node.value());
                words_of.is_some_and(|said| said == words)
            };
            let (_, node) = (tree.nodes.iter())
                .find(|(_, node)| said(node))
                .unwrap_or_else(|| panic!("{view_mode:?} 没写 {words}"));
            node.bounds().expect("画在窗口里")
        };
        assert!(place("R").y1 < place("没有权限").y0, "{view_mode:?}");
    }
}
