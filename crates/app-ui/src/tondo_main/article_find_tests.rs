//! 就地改 Markdown 的窗口里 Ctrl+F：从头走一遍，看选中的是哪一处、键盘在哪。

use tondo::{InputEvent, Key, PointerButton};
use tondo_ui::markdown::MarkdownEditor;

use super::{Desk, MainShell, Modifiers};

const SHIFT: Modifiers = Modifiers {
    ctrl: false,
    shift: true,
    alt: false,
    logo: false,
};

/// 选中的是原文第几个字节起的什么。
fn selected(desk: &Desk) -> (usize, String) {
    let draft = &desk.article().draft;
    let range = draft.selection();
    let words = draft.with_source(|source| source[range.clone()].to_owned());
    (range.start, words)
}

fn press(desk: &mut Desk, key: Key, modifiers: Modifiers) {
    desk.key(key, None, modifiers);
}

/// 查找条开着，点一下正文开头。
fn click_into_the_words(desk: &mut Desk) {
    let runtime = &desk.main.runtime;
    let bounds = runtime.bounds_of::<MarkdownEditor<MainShell>>(desk.window)[0];
    let (x, y) = (f64::from(bounds.x + 1), f64::from(bounds.y + 8));
    let button = PointerButton::Primary;
    desk.send(InputEvent::PointerMoved { x, y });
    desk.send(InputEvent::PointerPressed { x, y, button });
    desk.send(InputEvent::PointerReleased { x, y, button });
}

const SOURCE: &str = "one apple\n\n**two** Apple\n\n[three](apple.html)\n";

#[test]
fn typing_in_the_bar_jumps_along_and_the_editor_takes_the_keyboard_back() {
    let mut desk = Desk::editing(SOURCE.as_bytes());
    desk.ctrl("f");
    desk.type_words("app");
    assert_eq!(selected(&desk), (4, "app".into()));
    assert!(desk.told("1/3"));
    press(&mut desk, Key::Enter, Modifiers::default());
    assert_eq!(selected(&desk), (19, "App".into()));
    press(&mut desk, Key::Function(3), Modifiers::default());
    assert_eq!(selected(&desk), (34, "app".into()), "链接的地址里也找得到");
    press(&mut desk, Key::Enter, Modifiers::default());
    assert_eq!(selected(&desk).0, 4, "到底了从头来");
    press(&mut desk, Key::Enter, SHIFT);
    assert_eq!(selected(&desk).0, 34, "到顶了从底下来");
    assert_eq!(desk.article().draft.text(), SOURCE, "字都打在条里");

    press(&mut desk, Key::Escape, Modifiers::default());
    assert!(desk.article().finding.is_none());
    desk.type_words("pear");
    let changed = SOURCE.replace("apple.html", "pearle.html");
    assert_eq!(desk.article().draft.text(), changed, "找到的那处接着改");
}

#[test]
fn a_longer_word_is_looked_for_from_where_the_search_began() {
    let mut desk = Desk::editing(b"start\n\nab\n\nabd\n\nabc abd");
    desk.ctrl("f");
    desk.type_words("abc");
    assert_eq!(selected(&desk).0, 16);
    press(&mut desk, Key::Backspace, Modifiers::default());
    assert_eq!(selected(&desk).0, 7, "回到开始找的地方往后头一处");
    desk.type_words("d");
    assert_eq!(selected(&desk).0, 11);
    // 没有了：停在刚才那处，条上说没有；又按 Ctrl+F 不拿选中的盖掉正在打的。
    desk.type_words("z");
    assert!(desk.told("No results"));
    desk.ctrl("f");
    assert_eq!(desk.article().sought.text, "abdz");
    desk.type_words("start");
    assert_eq!(desk.article().sought.text, "start", "又全选了，打字就换掉");
}

#[test]
fn matches_follow_what_is_typed_and_f3_searches_again() {
    let mut desk = Desk::editing(b"cat dog cat");
    desk.ctrl("f");
    desk.type_words("cat");
    assert!(desk.told("1/2"));
    press(&mut desk, Key::Escape, Modifiers::default());
    press(&mut desk, Key::End, Modifiers::default());
    press(&mut desk, Key::Function(3), Modifiers::default());
    assert_eq!(
        selected(&desk),
        (0, "cat".into()),
        "没开着时按 F3 找上回的词"
    );
    click_into_the_words(&mut desk);
    desk.type_words("cat ");
    assert_eq!(desk.article().draft.text(), "cat cat dog cat");
    assert!(desk.told("/3"), "改了字重新数");
    press(&mut desk, Key::Escape, Modifiers::default());
    assert!(desk.article().finding.is_none(), "键盘在正文里也能收起条");
    press(&mut desk, Key::Escape, Modifiers::default());
    desk.type_words("a ");
    assert_eq!(desk.article().draft.text(), "cat a cat dog cat");
}

#[test]
fn ctrl_f_looks_for_the_selected_words() {
    let mut desk = Desk::editing(b"cat dog cat dog");
    for _ in 0..3 {
        press(&mut desk, Key::Right, SHIFT);
    }
    desk.ctrl("f");
    assert_eq!(desk.article().sought.text, "cat");
    assert!(desk.told("1/2"));
    press(&mut desk, Key::Enter, Modifiers::default());
    assert_eq!(selected(&desk).0, 8);
}
