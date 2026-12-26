//! 键交给状态机：状态机的键盘处理收 `bennu_ui_types::keyboard` 的键，这里构造一个交进去。

use bennu_ui_types::keyboard::{key::Named, Key, Modifiers};
use tondo::KeyInput;

use crate::model::Message;
use crate::shortcuts::{MoveExtent, MoveStep, SelectionMove};

/// 单按修饰键、认不出的键不交（状态机也不认）。
pub(super) fn key_pressed(input: &KeyInput) -> Option<Message> {
    let named = |named: Named| -> Option<Key> { Some(Key::Named(named)) };
    let modified_key = match input.key {
        tondo::Key::Other => match input.text.as_deref()? {
            " " => named(Named::Space),
            text => Some(Key::Character(text.into())),
        },
        tondo::Key::Up => named(Named::ArrowUp),
        tondo::Key::Down => named(Named::ArrowDown),
        tondo::Key::Left => named(Named::ArrowLeft),
        tondo::Key::Right => named(Named::ArrowRight),
        tondo::Key::Home => named(Named::Home),
        tondo::Key::End => named(Named::End),
        tondo::Key::PageUp => named(Named::PageUp),
        tondo::Key::PageDown => named(Named::PageDown),
        tondo::Key::Backspace => named(Named::Backspace),
        tondo::Key::Insert => named(Named::Insert),
        tondo::Key::Delete => named(Named::Delete),
        tondo::Key::Enter => named(Named::Enter),
        tondo::Key::Escape => named(Named::Escape),
        tondo::Key::Tab => named(Named::Tab),
        tondo::Key::Function(number) => named(function_key(number)?),
        tondo::Key::Menu => named(Named::ContextMenu),
        tondo::Key::Copy => named(Named::Copy),
        tondo::Key::Cut => named(Named::Cut),
        tondo::Key::Paste => named(Named::Paste),
        tondo::Key::Modifier => None,
    }?;
    // `key` 是不带 Shift 的那个字（终端里的 Ctrl+Shift+C 要认成 c，不然当成 Ctrl+C 打进去），
    // 打出来的是 `modified_key`。
    let key = match (&modified_key, input.modifiers.shift) {
        (Key::Character(text), true) => Key::Character(text.to_lowercase().into()),
        (Key::Character(_), false) | (Key::Named(_) | Key::Unidentified, _) => modified_key.clone(),
    };
    Some(Message::KeyboardKeyPressed {
        key,
        modified_key,
        modifiers: modifiers(input.modifiers),
    })
}

pub(super) fn modifiers(held: tondo::Modifiers) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::SHIFT, held.shift);
    modifiers.set(Modifiers::CTRL, held.ctrl);
    modifiers.set(Modifiers::ALT, held.alt);
    modifiers.set(Modifiers::LOGO, held.logo);
    modifiers
}

/// 走这一步的方向键：不带 Shift 是挪光标，带着是扩选。
pub(super) fn moving(movement: SelectionMove) -> KeyInput {
    KeyInput {
        key: match movement.step {
            MoveStep::Up => tondo::Key::Up,
            MoveStep::Down => tondo::Key::Down,
            MoveStep::Left => tondo::Key::Left,
            MoveStep::Right => tondo::Key::Right,
            MoveStep::PageUp => tondo::Key::PageUp,
            MoveStep::PageDown => tondo::Key::PageDown,
            MoveStep::First => tondo::Key::Home,
            MoveStep::Last => tondo::Key::End,
        },
        text: None,
        modifiers: tondo::Modifiers {
            shift: movement.extent == MoveExtent::FromAnchor,
            ..tondo::Modifiers::default()
        },
    }
}

fn function_key(number: u8) -> Option<Named> {
    Some(match number {
        1 => Named::F1,
        2 => Named::F2,
        3 => Named::F3,
        4 => Named::F4,
        5 => Named::F5,
        6 => Named::F6,
        7 => Named::F7,
        8 => Named::F8,
        9 => Named::F9,
        10 => Named::F10,
        11 => Named::F11,
        12 => Named::F12,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 终端里 Ctrl+Shift+C 是复制：状态机按不带 Shift 的字认它，打进去的才是带 Shift 的字。
    #[test]
    fn a_shifted_letter_is_the_plain_letter_typing_the_capital() {
        let input = KeyInput {
            key: tondo::Key::Other,
            text: Some("C".to_owned()),
            modifiers: tondo::Modifiers {
                ctrl: true,
                shift: true,
                ..tondo::Modifiers::default()
            },
        };
        let Some(Message::KeyboardKeyPressed {
            key, modified_key, ..
        }) = key_pressed(&input)
        else {
            panic!("字母键交给状态机");
        };
        assert_eq!(key, Key::Character("c".into()));
        assert_eq!(modified_key, Key::Character("C".into()));
    }
    /// 终端里的程序拿 Insert 切换插入和改写、标记文件：这个键漏掉的话按了没有一点反应。
    #[test]
    fn the_insert_key_reaches_the_program_in_the_terminal() {
        let input = KeyInput {
            key: tondo::Key::Insert,
            text: None,
            modifiers: tondo::Modifiers::default(),
        };
        let Some(Message::KeyboardKeyPressed {
            modified_key,
            modifiers,
            ..
        }) = key_pressed(&input)
        else {
            panic!("Insert 交给状态机");
        };
        let typed = crate::terminal_panel::input::input_for_key(
            &modified_key,
            modifiers,
            alacritty_terminal::term::TermMode::empty(),
        );
        assert_eq!(typed.into_bytes(), b"\x1b[2~");
    }
}
