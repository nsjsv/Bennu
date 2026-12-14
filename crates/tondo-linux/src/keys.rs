//! 按键：键符换成 [`tondo::Key`]、打出的字。Wayland、X11 都经 xkbcommon，一样处理。

use tondo::{Key, KeyInput, Modifiers};
use xkbcommon::xkb::Keysym;

/// 一次按键交给应用的样子。`utf8` 是键盘库按现在的布局、修饰键给的字。
pub(crate) fn key_input(keysym: Keysym, utf8: Option<String>, modifiers: Modifiers) -> KeyInput {
    // 按着 Ctrl 时键盘库把字母换成控制字符（Ctrl+C 是 0x03）：快捷键要的是那个字母，从键符取回来。
    let text = utf8
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        .or_else(|| {
            keysym
                .key_char()
                .filter(|letter| !letter.is_control())
                .map(String::from)
        });
    KeyInput {
        key: key_from_keysym(keysym),
        text,
        modifiers,
    }
}

fn key_from_keysym(keysym: Keysym) -> Key {
    match keysym {
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Escape => Key::Escape,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        // F1 到 F35 的键符是连着的。
        _ if (Keysym::F1..=Keysym::F35).contains(&keysym) => {
            Key::Function((keysym.raw() - Keysym::F1.raw() + 1) as u8)
        }
        _ => Key::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::key_from_keysym;
    use tondo::Key;
    use xkbcommon::xkb::Keysym;

    #[test]
    fn function_keys_keep_their_number() {
        assert_eq!(key_from_keysym(Keysym::F1), Key::Function(1));
        assert_eq!(key_from_keysym(Keysym::F11), Key::Function(11));
        assert_eq!(key_from_keysym(Keysym::F35), Key::Function(35));
        assert_eq!(key_from_keysym(Keysym::Print), Key::Other);
    }
}
