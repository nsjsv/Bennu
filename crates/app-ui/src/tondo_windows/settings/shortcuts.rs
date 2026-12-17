//! 「快捷键」：字母键打字跳转还是 vim 命令；每个命令、动作一行，右边是它的键，点一个键重录、点 + 加一个。
//! 录键的那一行（动作编辑页里也有）在这里。

use bennu_theme::icons::IconSymbol;
use tondo::{Key, KeyInput};
use tondo_ui::{
    button, container, icon_button, key_capture, reveal, row, space, tooltip, Align, Edges, Element,
};

use super::chrome::page;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::shortcuts::{
    CaptureRejection, CaptureSlot, KeyPress, LetterMode, ShortcutAction, ShortcutTarget,
};
use crate::tondo_windows::app::WindowsApp;
use crate::tondo_windows::page::{
    described_group, group, setting, trailing_setting, unfolding, Choices, Note,
};

/// 键和键、键和后面的按钮隔多远（逻辑像素）。
const KEY_GAP: f32 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShortcutsPage {
    letters: Choices<LetterMode>,
    groups: Vec<(String, Vec<KeyRow>)>,
}

/// 一个命令或动作的键。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct KeyRow {
    target: ShortcutTarget,
    label: String,
    keys: Vec<String>,
    /// 改过：给「恢复默认」（动作没有默认的键，是删掉键）。
    customized: bool,
    /// 正在给这一行录键：录哪个位置，下面那句话（Esc 取消，或者按的键为什么不行）。
    capture: Option<(CaptureSlot, Note)>,
}

impl ShortcutsPage {
    pub(super) fn of(browser: &FileBrowser) -> Self {
        let mut groups: Vec<(String, Vec<KeyRow>)> = Vec::new();
        let mut current = None;
        for action in ShortcutAction::all().iter().copied() {
            if current != Some(action.group()) {
                current = Some(action.group());
                groups.push((action.group().label(), Vec::new()));
            }
            let rows = &mut groups.last_mut().expect("刚放进去一组").1;
            rows.push(KeyRow::of(browser, action.into()));
        }
        let actions: Vec<KeyRow> = browser
            .action_library
            .shortcut_targets()
            .map(|(id, _)| KeyRow::of(browser, ShortcutTarget::Action(id)))
            .collect();
        if !actions.is_empty() {
            groups.push((tr!("Actions"), actions));
        }
        Self {
            letters: Choices::new(
                LetterMode::ALL,
                |mode| mode.label(),
                &browser.user_config().letter_mode,
            ),
            groups,
        }
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let mut groups = vec![group(
            None,
            vec![setting(
                tr!("Letter Keys"),
                Some(Note::Hint(tr!(
                    "What plain letters do in the file list. With Vim commands, h j k l move, y x p copy, cut and paste, d moves to the trash and / jumps to a name; F1 lists them all."
                ))),
                self.letters.segmented(Message::LetterModeSelected),
            )],
        )];
        for (index, (label, rows)) in self.groups.iter().enumerate() {
            let entries = rows.iter().map(|each| each.view(app)).collect();
            groups.push(match index {
                0 => described_group(
                    label.clone(),
                    tr!("Click a key to record a new one, or + to add another key."),
                    entries,
                ),
                _ => group(Some(label.clone()), entries),
            });
        }
        page(app, groups)
    }
}

impl KeyRow {
    pub(super) fn of(browser: &FileBrowser, target: ShortcutTarget) -> Self {
        let capture = browser
            .shortcut_capture
            .as_ref()
            .filter(|capture| capture.target == target)
            .map(|capture| {
                let note = match &capture.rejection {
                    None => Note::Hint(tr!("Esc cancels.")),
                    Some(CaptureRejection::Unsupported) => Note::Error(tr!(
                        "This key cannot be used. Use a function key, a named key, or a letter or digit with Ctrl or Alt."
                    )),
                    Some(CaptureRejection::LetterKey) => Note::Error(tr!(
                        "Single letters, digits and symbols are for typing to jump to files and for Vim commands. Add Ctrl or Alt."
                    )),
                    Some(CaptureRejection::Reserved) => Note::Error(tr!(
                        "Movement keys, Esc, Tab and Alt+1…9 are fixed and cannot be reassigned."
                    )),
                    Some(CaptureRejection::Conflict { key, target }) => Note::Error(tr!(
                        "%1 conflicts with %2.",
                        key.display_label(),
                        browser.shortcut_target_label(target)
                    )),
                };
                (capture.slot, note)
            });
        Self {
            label: browser.shortcut_target_label(&target),
            keys: browser
                .keymap()
                .keys(target.clone())
                .iter()
                .map(|key| key.display_label())
                .collect(),
            customized: browser
                .user_config()
                .shortcuts
                .is_customized(target.clone()),
            capture,
            target,
        }
    }

    /// 名字在左，键在右，后面是「加一个键」，改过的再加「恢复默认」；正在录时下面展开一行说怎么录。
    ///
    /// 键按位置给 key：点一个键，那个键就地变成录键的样子；「加一个键」是最后一个位置上从后面弹出来的录键块，
    /// 录好了它就是新的那个键（同一块变回按钮），取消了收回去。
    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let capturing = self.capture.as_ref().map(|(slot, _)| *slot);
        // 第一个键前面不空；后面的各自带着前面的间距，弹出、收回时一起撑开、收起。
        let gap = |index: usize| if index == 0 { 0.0 } else { KEY_GAP };
        let mut controls: Vec<Element<WindowsApp>> = Vec::new();
        for (index, label) in self.keys.iter().enumerate() {
            let slot = CaptureSlot::Replace(index);
            let key = self.key(label, slot, capturing == Some(slot));
            controls.push(Element::from(reveal(Some(key)).gap(gap(index))).key(index));
        }
        let adding =
            (capturing == Some(CaptureSlot::Add)).then(|| self.key("", CaptureSlot::Add, true));
        controls.push(Element::from(reveal(adding).gap(gap(self.keys.len()))).key(self.keys.len()));
        let target = self.target.clone();
        controls.push(spaced(tooltip(
            icon_button(app.symbol(IconSymbol::Plus)).on_press(move |app: &mut WindowsApp| {
                app.send(Message::ShortcutCaptureStarted(
                    target.clone(),
                    CaptureSlot::Add,
                ));
            }),
            tr!("Add a Key"),
        )));
        // 没改过的行留出同宽的空位，各行的按钮才上下对齐。
        controls.push(spaced(match self.customized {
            true => {
                let target = self.target.clone();
                tooltip(
                    icon_button(app.symbol(IconSymbol::RotateCcw)).on_press(
                        move |app: &mut WindowsApp| {
                            app.send(Message::ShortcutBindingReset(target.clone()));
                        },
                    ),
                    tr!("Reset"),
                )
                .into()
            }
            false => Element::from(space(36, 36)),
        }));
        let keys = trailing_setting(self.label.clone(), None, row(controls).align(Align::Center));
        unfolding(
            keys,
            self.capture
                .as_ref()
                .map(|capture| self.capture_row(capture)),
        )
    }

    /// 一个键：点了录这个位置，录着时收按的键。
    fn key(&self, label: &str, slot: CaptureSlot, recording: bool) -> Element<WindowsApp> {
        let target = self.target.clone();
        key_capture(label, recording)
            .placeholder(tr!("Press keys..."))
            .on_press(move |app: &mut WindowsApp| {
                app.send(Message::ShortcutCaptureStarted(target.clone(), slot));
            })
            .on_key(record)
            .into()
    }

    /// 录着时下面那一行：怎么录（或者按的键为什么不行），取消、删掉这个键。
    fn capture_row(&self, (slot, note): &(CaptureSlot, Note)) -> Element<WindowsApp> {
        let mut buttons: Vec<Element<WindowsApp>> = vec![button(tr!("Cancel"))
            .plain()
            .on_press(|app: &mut WindowsApp| app.send(Message::ShortcutCaptureCanceled))
            .into()];
        if matches!(slot, CaptureSlot::Replace(_)) {
            buttons.push(
                button(tr!("Remove This Key"))
                    .plain()
                    .on_press(|app: &mut WindowsApp| {
                        app.send(Message::ShortcutCapturedKeyRemoved);
                    })
                    .into(),
            );
        }
        container(trailing_setting(
            tr!("Press the new keys for %1", self.label),
            Some(note.clone()),
            row(buttons).gap(4.0),
        ))
        .padding(Edges {
            left: 16.0,
            ..Edges::ZERO
        })
        .width(tondo_ui::fill())
        .into()
    }
}

/// 键后面的按钮和前面隔开一点。
fn spaced(control: impl Into<Element<WindowsApp>>) -> Element<WindowsApp> {
    container(control.into())
        .padding(Edges {
            left: KEY_GAP,
            ..Edges::ZERO
        })
        .into()
}

/// 单按的修饰键是组合键的开头，不算；Esc 是固定键，按它就是取消。
fn record(app: &mut WindowsApp, input: &KeyInput) {
    match input.key {
        Key::Escape => app.send(Message::ShortcutCaptureCanceled),
        Key::Modifier => {}
        _ => app.send(Message::ShortcutKeyRecorded(KeyPress::from_tondo(input))),
    }
}
