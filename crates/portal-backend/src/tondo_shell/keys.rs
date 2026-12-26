//! Tondo 交来的键换成门户键盘路由（`keyboard_route`）认的键（`bennu_ui_types::keyboard`）。

use bennu_ui_types::keyboard::{self, key::Named};
use tondo::{Key, KeyInput, Modifiers};

/// 门户的键盘路由要的键和修饰键。单按的修饰键、认不出的键不交。
pub(super) fn routed_key(input: &KeyInput) -> Option<(keyboard::Key, keyboard::Modifiers)> {
    let named = |named| Some(keyboard::Key::Named(named));
    let key = match input.key {
        Key::Up => named(Named::ArrowUp),
        Key::Down => named(Named::ArrowDown),
        Key::Left => named(Named::ArrowLeft),
        Key::Right => named(Named::ArrowRight),
        Key::Home => named(Named::Home),
        Key::End => named(Named::End),
        Key::PageUp => named(Named::PageUp),
        Key::PageDown => named(Named::PageDown),
        Key::Backspace => named(Named::Backspace),
        Key::Delete => named(Named::Delete),
        Key::Enter => named(Named::Enter),
        Key::Escape => named(Named::Escape),
        Key::Tab => named(Named::Tab),
        Key::Function(2) => named(Named::F2),
        Key::Function(5) => named(Named::F5),
        Key::Menu => named(Named::ContextMenu),
        Key::Copy => named(Named::Copy),
        Key::Cut => named(Named::Cut),
        Key::Paste => named(Named::Paste),
        Key::Other => match input.text.as_deref() {
            // 空格是有名字的键（预览开关），不和打字的字混。
            Some(" ") => named(Named::Space),
            Some(text) if !text.is_empty() => {
                Some(keyboard::Key::Character(text.to_lowercase().into()))
            }
            _ => None,
        },
        Key::Insert | Key::Function(_) | Key::Modifier => None,
    }?;
    Some((key, routed_modifiers(input.modifiers)))
}

pub(super) fn routed_modifiers(held: Modifiers) -> keyboard::Modifiers {
    let mut modifiers = keyboard::Modifiers::empty();
    modifiers.set(keyboard::Modifiers::CTRL, held.ctrl);
    modifiers.set(keyboard::Modifiers::SHIFT, held.shift);
    modifiers.set(keyboard::Modifiers::ALT, held.alt);
    modifiers.set(keyboard::Modifiers::LOGO, held.logo);
    modifiers
}
