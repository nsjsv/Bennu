//! F1 快捷键一览的开关和筛选。

use crate::task::Task;
use bennu_ui_types::keyboard;

use super::FileBrowser;
use crate::model::{Message, SettingsCategory};
use crate::shortcuts::{fixed_key, FixedKey, KeyArea, KeyPress, ShortcutAction};

#[derive(Debug, Default)]
pub(crate) struct ShortcutHelp {
    /// 筛选框里打的字。
    pub(crate) query: String,
}

#[derive(Debug, Clone)]
pub(crate) enum ShortcutHelpMessage {
    Filtered(String),
    /// 去设置里改键：一览关掉，不挡着设置窗口后面的主窗口。
    CustomizeRequested,
}

impl FileBrowser {
    pub(super) fn toggle_shortcut_help(&mut self) -> Task<Message> {
        self.shortcut_help = match self.shortcut_help {
            Some(_) => None,
            None => Some(ShortcutHelp::default()),
        };
        Task::none()
    }

    pub(super) fn handle_shortcut_help_message(
        &mut self,
        message: ShortcutHelpMessage,
    ) -> Task<Message> {
        match message {
            ShortcutHelpMessage::Filtered(query) => {
                // 关掉的那一下还在路上的字不把它又打开。
                if let Some(help) = &mut self.shortcut_help {
                    help.query = query;
                }
                Task::none()
            }
            ShortcutHelpMessage::CustomizeRequested => {
                self.shortcut_help = None;
                Task::batch([
                    self.open_settings(),
                    self.select_settings_category(SettingsCategory::Shortcuts),
                ])
            }
        }
    }

    /// 一览开着时筛选框没用掉的键只认关掉它的（Esc、一览自己的键），别的都不穿透到后面。
    pub(super) fn shortcut_help_key(
        &mut self,
        key: &keyboard::Key,
        modifiers: keyboard::Modifiers,
    ) -> Task<Message> {
        let Some(press) = KeyPress::from_key(key, modifiers) else {
            return Task::none();
        };
        let closes = fixed_key(&press) == Some(FixedKey::Escape)
            || self.keymap().target_for(KeyArea::FileBrowser, &press)
                == Some(ShortcutAction::ShowShortcuts.into());
        if closes {
            self.shortcut_help = None;
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use bennu_ui_types::keyboard::{key, Key, Modifiers};

    use super::*;
    use crate::config;

    fn press(browser: &mut FileBrowser, key: Key, modifiers: Modifiers) {
        drop(browser.handle_keyboard_key_pressed(key.clone(), key, modifiers));
    }

    #[test]
    fn f1_opens_the_sheet_which_swallows_other_keys_until_closed() {
        let mut browser = FileBrowser::new(config::default_user_config()).0;
        press(
            &mut browser,
            Key::Named(key::Named::F1),
            Modifiers::default(),
        );
        assert!(browser.shortcut_help.is_some());

        press(&mut browser, Key::Character("t".into()), Modifiers::CTRL);
        assert_eq!(browser.pane().tabs.len(), 1, "Ctrl+T 不穿透");
        press(
            &mut browser,
            Key::Named(key::Named::Escape),
            Modifiers::default(),
        );
        assert!(browser.shortcut_help.is_none());

        press(
            &mut browser,
            Key::Character("/".into()),
            Modifiers::CTRL | Modifiers::SHIFT,
        );
        assert!(browser.shortcut_help.is_some());
        press(
            &mut browser,
            Key::Named(key::Named::F1),
            Modifiers::default(),
        );
        assert!(browser.shortcut_help.is_none());
    }
}
