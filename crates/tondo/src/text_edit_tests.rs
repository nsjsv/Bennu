//! 输入框里的编辑：按字素挪、删，拼字，选中，按词挪、删，撤销、重做。

use super::{Preedit, TextEdit};
use crate::{Key, KeyInput, Modifiers};

fn press(edit: &mut TextEdit, key: Key) {
    edit.key(&KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    });
}

fn shift(edit: &mut TextEdit, key: Key) {
    edit.key(&KeyInput {
        key,
        text: None,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    });
}

#[test]
fn cursor_moves_and_deletes_whole_graphemes() {
    let mut edit = TextEdit::default();
    // 「é」用组合字符写成两个码点，「👍🏽」是两个码点的表情。
    edit.insert("ae\u{301}👍🏽中");
    press(&mut edit, Key::Left);
    press(&mut edit, Key::Left);
    press(&mut edit, Key::Backspace);
    assert_eq!(edit.text(), "a👍🏽中");
    press(&mut edit, Key::Delete);
    assert_eq!(edit.text(), "a中");
}

#[test]
fn preedit_shows_at_the_cursor_without_changing_text() {
    let mut edit = TextEdit::default();
    edit.insert("文件");
    press(&mut edit, Key::Left);
    edit.set_preedit(Some(Preedit {
        text: "guan".into(),
        cursor: Some((2, 2)),
    }));
    let shown = edit.displayed();
    assert_eq!(shown.text, "文guan件");
    assert_eq!(shown.preedit, Some(3..7));
    assert_eq!(shown.cursor, 5);
    assert_eq!(edit.text(), "文件");
    // 输入法把整段拼写标出来时，光标在这段的末尾。
    edit.set_preedit(Some(Preedit {
        text: "wen jian".into(),
        cursor: Some((0, 8)),
    }));
    assert_eq!(edit.displayed().cursor, 3 + 8);
}

#[test]
fn placing_the_cursor_never_splits_a_grapheme() {
    let mut edit = TextEdit::default();
    edit.insert("ae\u{301}b");
    // 字节 2 在「é」的组合符中间：落到「é」的开头。
    edit.place_cursor(2);
    edit.insert("x");
    assert_eq!(edit.text(), "axe\u{301}b");
    edit.set_text("新的");
    edit.place_cursor(100);
    edit.insert("!");
    assert_eq!(edit.text(), "新的!");
}

#[test]
fn shift_selects_and_typing_replaces_the_selection() {
    let mut edit = TextEdit::default();
    edit.insert("文件夹名");
    shift(&mut edit, Key::Left);
    shift(&mut edit, Key::Left);
    assert_eq!(edit.selected_text(), "夹名");
    edit.insert("名称");
    assert_eq!(edit.text(), "文件名称");
    edit.select_all();
    press(&mut edit, Key::Left);
    assert_eq!(
        (edit.cursor(), edit.selection()),
        (0, None),
        "不按 Shift 往左：落到选中那段的开头"
    );
    edit.select(3..6);
    press(&mut edit, Key::Backspace);
    assert_eq!(edit.text(), "文名称");
    edit.select(0..3);
    edit.set_preedit(Some(Preedit {
        text: "wen".into(),
        cursor: None,
    }));
    assert_eq!(edit.text(), "名称", "开始拼字时选中的被换掉");
}

#[test]
fn delete_surrounding_never_splits_a_character() {
    let mut edit = TextEdit::default();
    edit.insert("中文");
    // 光标前 4 字节落在「中」的中间：收到「中」的开头。
    edit.delete_surrounding(4, 0);
    assert_eq!(edit.text(), "");
}

fn ctrl(edit: &mut TextEdit, key: Key, text: Option<&str>, shift: bool) {
    edit.key(&KeyInput {
        key,
        text: text.map(str::to_owned),
        modifiers: Modifiers {
            ctrl: true,
            shift,
            ..Modifiers::default()
        },
    });
}

fn type_text(edit: &mut TextEdit, text: &str) {
    for letter in text.chars() {
        edit.key(&KeyInput {
            key: Key::Other,
            text: Some(letter.to_string()),
            modifiers: Modifiers::default(),
        });
    }
}

/// 连着打的字一个词一步、连着的删除一步、粘贴一步；撤销一步步退，重做一步步回来，光标跟着回去。
#[test]
fn undo_steps_back_a_word_at_a_time_and_redo_comes_back() {
    let mut edit = TextEdit::default();
    type_text(&mut edit, "hello world");
    edit.insert(" again");
    press(&mut edit, Key::Backspace);
    press(&mut edit, Key::Backspace);
    assert_eq!(edit.text(), "hello world aga");
    ctrl(&mut edit, Key::Other, Some("z"), false);
    assert_eq!(edit.text(), "hello world again", "两下退格一步");
    ctrl(&mut edit, Key::Other, Some("z"), false);
    assert_eq!(edit.text(), "hello world", "粘贴的一步");
    ctrl(&mut edit, Key::Other, Some("z"), false);
    assert_eq!(edit.text(), "hello ", "打的字一个词一步");
    assert_eq!(edit.cursor(), 6);
    ctrl(&mut edit, Key::Other, Some("z"), false);
    assert_eq!(edit.text(), "");
    ctrl(&mut edit, Key::Other, Some("z"), false);
    assert_eq!(edit.text(), "", "没得撤了");
    ctrl(&mut edit, Key::Other, Some("Z"), true);
    ctrl(&mut edit, Key::Other, Some("y"), false);
    assert_eq!(edit.text(), "hello world");
    // 撤销以后又改了：重做的那几步丢掉。
    ctrl(&mut edit, Key::Other, Some("z"), false);
    type_text(&mut edit, "there");
    ctrl(&mut edit, Key::Other, Some("y"), false);
    assert_eq!(edit.text(), "hello there");
}

/// 挪过光标、选中一段再打的字另起一步：撤销回到选中前的字，不连着前面打的一起退。
#[test]
fn typing_over_a_selection_is_its_own_step() {
    let mut edit = TextEdit::default();
    type_text(&mut edit, "abc");
    edit.select(0..3);
    type_text(&mut edit, "x");
    assert_eq!(edit.text(), "x");
    ctrl(&mut edit, Key::Other, Some("z"), false);
    assert_eq!(edit.text(), "abc");
    assert_eq!(edit.selected_text(), "abc", "选中的也回来");
}

/// 应用换了值：历史清掉（撤回去的是应用不认的样子）；记得的步数有上限。
#[test]
fn a_new_value_from_the_app_forgets_the_history_and_it_is_bounded() {
    let mut edit = TextEdit::default();
    type_text(&mut edit, "abc");
    edit.set_text("新的");
    ctrl(&mut edit, Key::Other, Some("z"), false);
    assert_eq!(edit.text(), "新的");
    for index in 0..(super::HISTORY_STEPS + 20) {
        edit.insert(&index.to_string());
    }
    assert_eq!(edit.history.undo.len(), super::HISTORY_STEPS);
}

/// Ctrl 加左右按词挪（跳过空格、标点，汉字一个字一个词），加 Shift 是按词选；Ctrl 加退格、Delete 按词删。
#[test]
fn ctrl_moves_and_deletes_whole_words() {
    let mut edit = TextEdit::default();
    edit.insert("open the file.txt, 打开文件");
    ctrl(&mut edit, Key::Left, None, false);
    assert_eq!(&edit.text()[edit.cursor()..], "件");
    edit.place_cursor(0);
    ctrl(&mut edit, Key::Right, None, false);
    assert_eq!(edit.cursor(), "open".len());
    ctrl(&mut edit, Key::Right, None, true);
    assert_eq!(edit.selected_text(), " the");
    edit.place_cursor("open the file.txt".len());
    ctrl(&mut edit, Key::Backspace, None, false);
    assert_eq!(edit.text(), "open the , 打开文件", "file.txt 是一个词");
    edit.place_cursor("open".len());
    ctrl(&mut edit, Key::Delete, None, false);
    assert_eq!(edit.text(), "open , 打开文件", "删到后一个词的末尾");
    ctrl(&mut edit, Key::Other, Some("z"), false);
    assert_eq!(edit.text(), "open the , 打开文件");
}
