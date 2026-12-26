//! 按键：键符换成 [`tondo::Key`]、打出的字。Wayland、X11 都经 xkbcommon，一样处理。

use tondo::{Key, KeyInput, Modifiers};
use xkbcommon::xkb::{Keycode, Keymap, Keysym};

/// 每个键在拉丁字母布局里的字（不按 Shift 的那一层）：按布局的先后，取第一个在这个键上是拉丁字母的。只在
/// 布局表换了时建，留下的只有这张小表。
#[derive(Default)]
pub(crate) struct LatinKeys {
    first: u32,
    keysyms: Box<[Keysym]>,
}

impl LatinKeys {
    pub(crate) fn new(keymap: &Keymap) -> Self {
        let first = keymap.min_keycode().raw();
        let keysyms = (first..=keymap.max_keycode().raw())
            .map(|code| {
                let code = Keycode::new(code);
                (0..keymap.num_layouts_for_key(code))
                    .filter_map(|layout| keymap.key_get_syms_by_level(code, layout, 0).first())
                    .copied()
                    .find(|keysym| is_latin(*keysym))
                    .unwrap_or(Keysym::NoSymbol)
            })
            .collect();
        Self { first, keysyms }
    }

    pub(crate) fn get(&self, code: Keycode) -> Option<Keysym> {
        let index = code.raw().checked_sub(self.first)?;
        self.keysyms
            .get(index as usize)
            .copied()
            .filter(|keysym| *keysym != Keysym::NoSymbol)
    }
}

/// 拉丁字母区（Latin-1）的键符：数字、标点、带附加符号的西欧字母也算，德文布局的 ü 不会被换成别的布局的字。
fn is_latin(keysym: Keysym) -> bool {
    keysym.raw() <= 0xff
}

/// 一次按键交给应用的样子。`utf8` 是键盘库按现在的布局、修饰键给的字，`latin` 查这个键在拉丁字母布局里的字
/// （[`LatinKeys`]），只在要换的时候查。
pub(crate) fn key_input(
    keysym: Keysym,
    utf8: Option<String>,
    modifiers: Modifiers,
    latin: impl FnOnce() -> Option<Keysym>,
) -> KeyInput {
    // 按着 Ctrl、Alt、Super 是快捷键，应用按拉丁字母认：换到俄文、希腊文这类布局时 Ctrl+C 打出的是 Ctrl+с，
    // 换成拉丁布局里同一个键的字才照样是复制。没按着这几个键是打字，不换。
    let shortcut = modifiers.ctrl || modifiers.alt || modifiers.logo;
    let (keysym, utf8) = match shortcut && !is_latin(keysym) {
        true => latin().map_or((keysym, utf8), |latin| (latin, None)),
        false => (keysym, utf8),
    };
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
        Keysym::Insert | Keysym::KP_Insert => Key::Insert,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Escape => Key::Escape,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        // F1 到 F35 的键符是连着的。
        _ if (Keysym::F1..=Keysym::F35).contains(&keysym) => {
            Key::Function((keysym.raw() - Keysym::F1.raw() + 1) as u8)
        }
        Keysym::Menu => Key::Menu,
        Keysym::XF86_Copy => Key::Copy,
        Keysym::XF86_Cut => Key::Cut,
        Keysym::XF86_Paste => Key::Paste,
        _ if keysym.is_modifier_key() => Key::Modifier,
        _ => Key::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::{key_from_keysym, key_input, LatinKeys};
    use tondo::{Key, Modifiers};
    use xkbcommon::xkb::{self, Keycode, Keysym};

    /// 物理上的 C 键、德文布局的 ü 键（evdev 码加 8）。
    const KEY_C: u32 = 54;
    const KEY_LEFTBRACE: u32 = 34;

    /// 布局表是 `layouts`（逗号分开），切到第 `active` 个布局，按着 `modifiers` 按下 `code`：交给应用的字。
    fn typed(layouts: &str, active: u32, modifiers: Modifiers, code: u32) -> Option<String> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            layouts,
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("系统里有 xkeyboard-config");
        let mut state = xkb::State::new(&keymap);
        let held = |on: bool, name: &str| u32::from(on) << keymap.mod_get_index(name);
        let mods =
            held(modifiers.ctrl, xkb::MOD_NAME_CTRL) | held(modifiers.alt, xkb::MOD_NAME_ALT);
        state.update_mask(mods, 0, 0, 0, 0, active);
        let code = Keycode::new(code);
        let utf8 = state.key_get_utf8(code);
        let latin = LatinKeys::new(&keymap);
        key_input(state.key_get_one_sym(code), Some(utf8), modifiers, || {
            latin.get(code)
        })
        .text
    }

    const CTRL: Modifiers = Modifiers {
        ctrl: true,
        shift: false,
        alt: false,
        logo: false,
    };

    #[test]
    fn shortcuts_on_non_latin_layouts_use_the_latin_letter_of_the_same_key() {
        assert_eq!(typed("us,ru", 1, CTRL, KEY_C).as_deref(), Some("c"));
        assert_eq!(typed("ru,us", 0, CTRL, KEY_C).as_deref(), Some("c"));
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(typed("us,ru", 1, alt, KEY_C).as_deref(), Some("c"));
        // 打字照旧是这个布局的字。
        assert_eq!(
            typed("us,ru", 1, Modifiers::default(), KEY_C).as_deref(),
            Some("с")
        );
        // 没有拉丁布局可找时不换。
        assert_eq!(typed("ru", 0, CTRL, KEY_C).as_deref(), Some("с"));
        // 西欧字母本来就是拉丁字母：德文布局下 Ctrl+ü 不换成英文布局同一个键的 [。
        assert_eq!(typed("de,us", 0, CTRL, KEY_LEFTBRACE).as_deref(), Some("ü"));
    }

    #[test]
    fn function_keys_keep_their_number() {
        assert_eq!(key_from_keysym(Keysym::F1), Key::Function(1));
        assert_eq!(key_from_keysym(Keysym::F11), Key::Function(11));
        assert_eq!(key_from_keysym(Keysym::F35), Key::Function(35));
        assert_eq!(key_from_keysym(Keysym::Print), Key::Other);
    }

    #[test]
    fn modifiers_pressed_alone_are_told_apart_from_unnamed_keys() {
        for modifier in [
            Keysym::Control_L,
            Keysym::Shift_R,
            Keysym::Alt_L,
            Keysym::Super_L,
            Keysym::ISO_Level3_Shift,
        ] {
            assert_eq!(key_from_keysym(modifier), Key::Modifier);
        }
        assert_eq!(key_from_keysym(Keysym::Menu), Key::Menu);
        assert_eq!(key_from_keysym(Keysym::Insert), Key::Insert);
        assert_eq!(key_from_keysym(Keysym::KP_Insert), Key::Insert);
        assert_eq!(key_from_keysym(Keysym::XF86_Paste), Key::Paste);
    }
}
