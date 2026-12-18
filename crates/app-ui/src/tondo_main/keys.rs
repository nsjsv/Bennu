//! 键交给状态机：状态机的键盘处理还收 iced 的键（阶段 4 换成 Tondo 的），这里照样构造一个交进去。

use iced::event::Status;
use iced::keyboard::{key::Named, Key, Modifiers};
use tondo::KeyInput;

use crate::model::Message;

/// 单按修饰键、认不出的键不交（状态机也不认）。
pub(super) fn key_pressed(input: &KeyInput) -> Option<Message> {
    let key = match input.key {
        tondo::Key::Other => match input.text.as_deref()? {
            " " => Key::Named(Named::Space),
            text => Key::Character(text.into()),
        },
        tondo::Key::Up => Key::Named(Named::ArrowUp),
        tondo::Key::Down => Key::Named(Named::ArrowDown),
        tondo::Key::Left => Key::Named(Named::ArrowLeft),
        tondo::Key::Right => Key::Named(Named::ArrowRight),
        tondo::Key::Home => Key::Named(Named::Home),
        tondo::Key::End => Key::Named(Named::End),
        tondo::Key::PageUp => Key::Named(Named::PageUp),
        tondo::Key::PageDown => Key::Named(Named::PageDown),
        tondo::Key::Backspace => Key::Named(Named::Backspace),
        tondo::Key::Delete => Key::Named(Named::Delete),
        tondo::Key::Enter => Key::Named(Named::Enter),
        tondo::Key::Escape => Key::Named(Named::Escape),
        tondo::Key::Tab => Key::Named(Named::Tab),
        tondo::Key::Function(number) => Key::Named(function_key(number)?),
        tondo::Key::Menu => Key::Named(Named::ContextMenu),
        tondo::Key::Copy => Key::Named(Named::Copy),
        tondo::Key::Cut => Key::Named(Named::Cut),
        tondo::Key::Paste => Key::Named(Named::Paste),
        tondo::Key::Modifier => return None,
    };
    Some(Message::KeyboardKeyPressed {
        modified_key: key.clone(),
        key,
        modifiers: modifiers(input.modifiers),
        // 交过来的都是控件没用掉的键。
        status: Status::Ignored,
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
