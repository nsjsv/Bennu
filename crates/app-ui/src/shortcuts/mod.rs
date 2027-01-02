mod action;
mod fixed_keys;
mod help_sheet;
mod key_press;
mod keymap;
mod letter_layer;
mod overrides;

pub(crate) use action::ShortcutGroup;
pub(crate) use action::{ShortcutAction, ShortcutReach, ShortcutScope};
pub(crate) use fixed_keys::{
    fixed_key, is_reserved, FixedKey, MoveExtent, MoveStep, SelectionMove,
};
pub(crate) use help_sheet::{shortcut_help_sections, HelpKeys, HelpRow, HelpSection};
#[cfg(test)]
pub(crate) use key_press::ShortcutKey;
pub(crate) use key_press::{KeyPress, NamedKey};
pub(crate) use keymap::{KeyArea, LiveKeymap, ShortcutConfig, ShortcutTarget};
pub(crate) use letter_layer::{LetterMode, VimCommand, VimFeed, VimState};

/// 一次落到文件区的按键：可改键的命令、绑了键的动作、固定的移动键，或字母层的一个字符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileContentKey {
    Action(ShortcutAction),
    UserAction(crate::actions::ActionId),
    Move(SelectionMove),
    Letter(TypedLetter),
}

/// 字母层收到的字符：不带 Ctrl/Alt 的字符键。`character` 是键盘布局给的不带修饰的字符
/// （Shift 另记），别的布局的字母也照样收。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TypedLetter {
    pub(crate) character: char,
    pub(crate) shift: bool,
}

impl TypedLetter {
    pub(crate) fn from_key(
        key: &bennu_ui_types::keyboard::Key,
        modifiers: bennu_ui_types::keyboard::Modifiers,
    ) -> Option<Self> {
        if modifiers.control() || modifiers.alt() || modifiers.logo() {
            return None;
        }
        let bennu_ui_types::keyboard::Key::Character(value) = key.as_ref() else {
            return None;
        };
        let character = value
            .chars()
            .next()
            .filter(|character| !character.is_control())?;
        Some(Self {
            character,
            shift: modifiers.shift(),
        })
    }
}

/// 设置页正在给哪个动作录键：替换第几个键，或加一个键。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureSlot {
    Replace(usize),
    Add,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CaptureRejection {
    Unsupported,
    LetterKey,
    Reserved,
    Conflict {
        key: KeyPress,
        target: ShortcutTarget,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShortcutCaptureState {
    pub(crate) target: ShortcutTarget,
    pub(crate) slot: CaptureSlot,
    pub(crate) rejection: Option<CaptureRejection>,
}

impl ShortcutCaptureState {
    pub(crate) fn new(target: ShortcutTarget, slot: CaptureSlot) -> Self {
        Self {
            target,
            slot,
            rejection: None,
        }
    }
}

impl<P: Fn(&crate::actions::ActionId) -> bool> LiveKeymap<'_, P> {
    /// 录到 `press` 之后这个目标的键列表；不能用时给出原因。
    pub(crate) fn keys_after_capture(
        &self,
        target: &ShortcutTarget,
        slot: CaptureSlot,
        press: KeyPress,
    ) -> Result<Vec<KeyPress>, CaptureRejection> {
        if press.is_letter_layer_key() {
            return Err(CaptureRejection::LetterKey);
        }
        if is_reserved(&press) {
            return Err(CaptureRejection::Reserved);
        }
        if let Some(other) = self.conflicting_target(target, &press) {
            return Err(CaptureRejection::Conflict {
                key: press,
                target: other,
            });
        }
        let mut keys = self.keys(target.clone());
        match slot {
            CaptureSlot::Replace(index) if index < keys.len() => {
                keys[index] = press;
                let mut seen = Vec::with_capacity(keys.len());
                keys.retain(|key| {
                    let first = !seen.contains(key);
                    seen.push(*key);
                    first
                });
            }
            CaptureSlot::Replace(_) | CaptureSlot::Add => {
                if !keys.contains(&press) {
                    keys.push(press);
                }
            }
        }
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_rejects_letter_layer_reserved_and_conflicting_keys() {
        let config = ShortcutConfig::default();
        let rename = ShortcutAction::RenameSelected;
        let slot = CaptureSlot::Replace(0);

        assert_eq!(
            config.live(|_| false).keys_after_capture(
                &rename.into(),
                slot,
                KeyPress::plain(ShortcutKey::Character('R'))
            ),
            Err(CaptureRejection::LetterKey)
        );
        assert_eq!(
            config.live(|_| false).keys_after_capture(
                &rename.into(),
                slot,
                KeyPress::named(NamedKey::Home)
            ),
            Err(CaptureRejection::Reserved)
        );
        assert_eq!(
            config
                .live(|_| false)
                .keys_after_capture(&rename.into(), slot, KeyPress::ctrl('D')),
            Err(CaptureRejection::Conflict {
                key: KeyPress::ctrl('D'),
                target: ShortcutAction::DuplicateSelected.into(),
            })
        );
    }

    #[test]
    fn capture_replaces_or_adds_without_duplicates() {
        let config = ShortcutConfig::default();
        let redo = ShortcutAction::Redo;
        let f12 = KeyPress::named(NamedKey::Function(12));

        assert_eq!(
            config
                .live(|_| false)
                .keys_after_capture(&redo.into(), CaptureSlot::Replace(1), f12),
            Ok(vec![KeyPress::ctrl_shift('Z'), f12])
        );
        assert_eq!(
            config
                .live(|_| false)
                .keys_after_capture(&redo.into(), CaptureSlot::Add, f12),
            Ok(vec![KeyPress::ctrl_shift('Z'), KeyPress::ctrl('Y'), f12])
        );
        assert_eq!(
            config.live(|_| false).keys_after_capture(
                &redo.into(),
                CaptureSlot::Replace(1),
                KeyPress::ctrl_shift('Z')
            ),
            Ok(vec![KeyPress::ctrl_shift('Z')])
        );
    }
}
