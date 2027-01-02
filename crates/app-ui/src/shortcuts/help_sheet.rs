//! F1 快捷键一览的内容：用户当前实际的键（改过的就是改后的），加上绑了键的动作、固定键、
//! vim 命令和预览窗口里的键。没绑键的不列：这里回答「能按什么」，绑键在设置里。视图只负责排版。

use super::action::{ShortcutAction, ShortcutGroup};
use super::key_press::KeyPress;
use super::keymap::{LiveKeymap, ShortcutTarget};
use super::letter_layer::LetterMode;
use crate::actions::ActionId;
use crate::app::toolbar_palette::entry_matches;
use crate::super_box::BoxMode;

pub(crate) struct HelpSection {
    pub(crate) title: String,
    pub(crate) rows: Vec<HelpRow>,
}

pub(crate) struct HelpRow {
    pub(crate) keys: HelpKeys,
    pub(crate) label: String,
}

pub(crate) enum HelpKeys {
    /// 按的键：一种或几种按法，每种是一起按（或者挨个按）的几个键。
    Pressed(Vec<Vec<String>>),
    /// 往框里打的字、用一句话说的键：照着写。
    Written(String),
}

impl HelpSection {
    /// 只留说明或者键对得上 `query` 的；组名对得上就整组都留（一个字母不算，那是在找键），一条都不剩的没有这一组。
    pub(crate) fn matching(mut self, query: &str) -> Option<Self> {
        let needle = query.trim().to_lowercase();
        let names_the_group =
            needle.chars().nth(1).is_some() && entry_matches(&self.title, &needle);
        if !names_the_group {
            self.rows.retain(|row| row.matches(&needle));
        }
        (!self.rows.is_empty()).then_some(self)
    }
}

impl HelpRow {
    fn matches(&self, needle: &str) -> bool {
        entry_matches(&self.label, needle)
            || match &self.keys {
                HelpKeys::Pressed(ways) => ways.iter().any(|keys| pressed_by(keys, needle)),
                HelpKeys::Written(words) => words.to_lowercase().contains(needle),
            }
    }
}

/// 打的是不是这几个键：「ctrl+z」说到的每个键都有就算，先说哪个都行；没打完的名字（「pg」）也认，一个字母只认那个
/// 字母的键，不然「c」把带 Ctrl 的全找出来。挨个按的连着打（「gg」）。
fn pressed_by(keys: &[String], needle: &str) -> bool {
    let keys: Vec<String> = keys.iter().map(|key| key.to_lowercase()).collect();
    let named = |typed: &str| {
        keys.iter().any(|key| match typed.chars().nth(1) {
            Some(_) => key.starts_with(typed),
            None => key == typed,
        })
    };
    let mut typed = needle.split(['+', ' ']).filter(|part| !part.is_empty());
    keys.concat() == needle || (typed.clone().next().is_some() && typed.all(named))
}

/// 固定的键，一种按法一个写法（「Ctrl+Enter」）。
fn press<const N: usize>(ways: [&str; N], label: String) -> HelpRow {
    let keys = |way: &str| match way {
        "+" => vec!["+".to_owned()],
        _ => way.split('+').map(str::to_owned).collect(),
    };
    HelpRow {
        keys: HelpKeys::Pressed(ways.into_iter().map(keys).collect()),
        label,
    }
}

/// vim 的命令：一个字母一下，挨个按。
fn letters<const N: usize>(ways: [&str; N], label: String) -> HelpRow {
    let keys = |way: &str| way.chars().map(String::from).collect();
    HelpRow {
        keys: HelpKeys::Pressed(ways.into_iter().map(keys).collect()),
        label,
    }
}

fn written(words: impl Into<String>, label: String) -> HelpRow {
    HelpRow {
        keys: HelpKeys::Written(words.into()),
        label,
    }
}

/// 现在绑着的键；一个都没绑的没有这一行。
fn bound(keys: &[KeyPress], label: String) -> Option<HelpRow> {
    (!keys.is_empty()).then(|| HelpRow {
        keys: HelpKeys::Pressed(keys.iter().map(KeyPress::key_names).collect()),
        label,
    })
}

fn labels(actions: &[ShortcutAction]) -> String {
    actions
        .iter()
        .map(|action| action.label())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// `actions` 是现在有的动作和服务菜单（和它们的名字）；只列出绑了键的。
pub(crate) fn shortcut_help_sections<'a>(
    keymap: &LiveKeymap<'_, impl Fn(&ActionId) -> bool>,
    actions: impl IntoIterator<Item = (ActionId, &'a str)>,
    letter_mode: LetterMode,
) -> Vec<HelpSection> {
    let mut sections = vec![moving_section(letter_mode)];
    let mut groups: Vec<(ShortcutGroup, Vec<HelpRow>)> = Vec::new();
    for action in ShortcutAction::all().iter().copied() {
        let entry = bound(&keymap.keys(action), action.label());
        match groups.last_mut() {
            Some((group, rows)) if *group == action.group() => rows.extend(entry),
            _ => groups.push((action.group(), Vec::from_iter(entry))),
        }
    }
    for (group, mut rows) in groups {
        if group == ShortcutGroup::Terminal {
            rows.push(press(
                ["Ctrl+Shift+C", "Ctrl+Shift+V"],
                labels(&[ShortcutAction::Copy, ShortcutAction::Paste]),
            ));
        }
        if !rows.is_empty() {
            sections.push(HelpSection {
                title: group.label(),
                rows,
            });
        }
    }
    let action_rows = actions
        .into_iter()
        .filter_map(|(id, name)| bound(&keymap.keys(ShortcutTarget::Action(id)), name.to_owned()))
        .collect::<Vec<_>>();
    if !action_rows.is_empty() {
        sections.push(HelpSection {
            title: tr!("Actions"),
            rows: action_rows,
        });
    }
    if letter_mode == LetterMode::Vim {
        sections.push(vim_section());
    }
    sections.push(super_box_section());
    sections.extend(preview_sections());
    sections
}

fn moving_section(letter_mode: LetterMode) -> HelpSection {
    let mut rows = vec![
        press(["↑", "↓", "←", "→"], tr!("Move the cursor")),
        press(["Home", "End"], tr!("First / last item")),
        press(["PgUp", "PgDn"], tr!("Previous / next page")),
        written(tr!("Shift + movement key"), tr!("Extend the selection")),
        press(
            ["Esc"],
            tr!("Close the top layer, then clear the selection"),
        ),
        press(["Alt+1…9"], tr!("Go to tab 1…9 (9 is the last one)")),
    ];
    if letter_mode == LetterMode::TypeToJump {
        rows.push(written(
            tr!("Type letters"),
            tr!("Jump to a name starting with them"),
        ));
    }
    HelpSection {
        title: tr!("Moving and Selecting"),
        rows,
    }
}

fn vim_section() -> HelpSection {
    use ShortcutAction as A;
    HelpSection {
        title: LetterMode::Vim.label(),
        rows: vec![
            letters(["h", "j", "k", "l"], tr!("Move the cursor")),
            letters(["J", "K"], tr!("Extend down / up")),
            letters(["gg", "G"], tr!("First / last item")),
            letters(["H", "L"], labels(&[A::NavigateBack, A::NavigateForward])),
            letters(["o"], A::OpenSelected.label()),
            letters(["y", "x", "p"], labels(&[A::Copy, A::Cut, A::Paste])),
            letters(["d", "D"], labels(&[A::Delete, A::DeletePermanently])),
            letters(["r"], A::RenameSelected.label()),
            letters(["a", "A"], labels(&[A::NewFile, A::NewFolder])),
            letters(["u", "U"], labels(&[A::Undo, A::Redo])),
            letters(["v"], tr!("Range selection (v again or Esc leaves it)")),
            letters(["."], A::ToggleHiddenFiles.label()),
            letters(["/"], tr!("Jump to a name (Enter finishes)")),
            letters(["n", "N"], tr!("Next / previous match")),
            letters(["s"], A::Search.label()),
            letters(["t", "q"], labels(&[A::NewTab, A::CloseTab])),
            letters(["gt", "gT"], tr!("Switch tabs")),
            press(["1…9"], tr!("Go to tab 1…9 (9 is the last one)")),
            letters(["cc"], A::CopyPath.label()),
            letters(["gh"], A::NavigateHome.label()),
        ],
    }
}

fn super_box_section() -> HelpSection {
    let mut rows = vec![
        press(["Tab"], tr!("Complete, or list the modes in an empty box")),
        press(["→"], tr!("Take the faded suggestion")),
        press(["Shift+Tab"], tr!("Next mode")),
    ];
    let tagged = |mode: BoxMode| mode.tag().map(|tag| written(tag, mode.prompt()));
    rows.extend(BoxMode::ALL.into_iter().filter_map(tagged));
    rows.extend([
        written("/  ~", tr!("Also starts a path")),
        written(
            tr!("type: time: size: tag:"),
            tr!("Narrow down the files, like type:images size:>10m"),
        ),
        written(
            "{n} {name} {stem} {ext}",
            tr!("In a new name: number, old name, old name without extension, extension"),
        ),
        written("$@", tr!("The selected items in a command ($argv in fish)")),
        written(
            tr!("*.mp4 | action"),
            tr!("Run an action on the matching files"),
        ),
        press(
            ["Ctrl+Enter"],
            tr!("Open the search page, or run the command in the terminal panel"),
        ),
        press(["Ctrl+S"], tr!("Save as a smart folder or an action")),
    ]);
    HelpSection {
        title: tr!("Super Box"),
        rows,
    }
}

fn preview_sections() -> [HelpSection; 3] {
    [
        HelpSection {
            title: tr!("Picture Preview"),
            rows: vec![
                press(["←", "→"], tr!("Previous / next picture")),
                press(
                    ["+", "-", "0", "1"],
                    tr!("Zoom in / out / fit / actual size"),
                ),
                press(["i"], tr!("Show or hide details")),
            ],
        },
        HelpSection {
            title: tr!("Audio and Video Preview"),
            rows: vec![
                press(["Enter"], tr!("Play or pause")),
                press(["←", "→"], tr!("Back / forward (Shift goes farther)")),
                press(["↑", "↓"], tr!("Volume up / down")),
                press(["f"], tr!("Full screen")),
                press(["i"], tr!("Show or hide details")),
            ],
        },
        HelpSection {
            title: tr!("Document Preview"),
            rows: vec![
                press(["PgUp", "PgDn"], tr!("Previous / next page")),
                press(["Home", "End"], tr!("Start / end")),
                press(["+", "-", "0"], tr!("Zoom in / out / fit width")),
                press(["Ctrl+F"], tr!("Find")),
                press(["F3", "Shift+F3"], tr!("Next / previous match")),
                press(["Ctrl+C"], ShortcutAction::Copy.label()),
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::KeyPress;
    use crate::shortcuts::ShortcutConfig;

    /// 说明是 `label` 的那一行的键，几种按法拿空格隔开。
    fn keys_of(sections: &[HelpSection], label: &str) -> Option<String> {
        let mut rows = sections.iter().flat_map(|section| &section.rows);
        rows.find(|row| row.label == label)
            .map(|row| match &row.keys {
                HelpKeys::Pressed(ways) => {
                    let ways: Vec<String> = ways.iter().map(|keys| keys.join("+")).collect();
                    ways.join(" ")
                }
                HelpKeys::Written(words) => words.clone(),
            })
    }

    fn sheet(config: &ShortcutConfig) -> Vec<HelpSection> {
        let keymap = config.live(|_| false);
        shortcut_help_sections(&keymap, std::iter::empty(), LetterMode::TypeToJump)
    }

    #[test]
    fn the_sheet_shows_the_keys_the_user_set_and_leaves_out_what_has_none() {
        let mut config = ShortcutConfig::default();
        let redo = ShortcutAction::Redo.label();
        let keys = keys_of(&sheet(&config), &redo);
        assert_eq!(keys.as_deref(), Some("Ctrl+Shift+Z Ctrl+Y"));

        config.set_keys(ShortcutAction::Redo, vec![KeyPress::ctrl('+')]);
        config.set_keys(ShortcutAction::RenameSelected, Vec::new());
        let changed = sheet(&config);
        assert_eq!(keys_of(&changed, &redo).as_deref(), Some("Ctrl++"));
        let rename = ShortcutAction::RenameSelected.label();
        assert_eq!(keys_of(&changed, &rename), None);
    }

    #[test]
    fn the_sheet_is_found_by_name_by_key_and_by_group() {
        let found = |query: &str| -> Vec<HelpSection> {
            let sections = sheet(&ShortcutConfig::default());
            let found = sections.into_iter();
            found
                .filter_map(|section| section.matching(query))
                .collect()
        };
        let redo = ShortcutAction::Redo.label();
        for query in ["redo", " Redo ", "ctrl+y", "shift+ctrl+", "CTRL+SHIFT+Z"] {
            assert!(keys_of(&found(query), &redo).is_some(), "{query}");
        }
        let undo = ShortcutAction::Undo.label();
        assert!(keys_of(&found("ctrl+y"), &undo).is_none());
        let documents = found(&tr!("Document Preview"));
        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0].rows.len(), 6);
        assert!(found("没有这样的键").is_empty());
    }

    #[test]
    fn one_letter_is_that_key_and_not_every_key_whose_name_has_it() {
        let paste = KeyPress::ctrl('V').key_names();
        assert!(pressed_by(&paste, "v"));
        assert!(pressed_by(&paste, "ct"));
        assert!(!pressed_by(&paste, "c"));
        assert!(!pressed_by(&paste, "shift+v"));
        assert!(pressed_by(&["g".to_owned(), "g".to_owned()], "gg"));
    }

    #[test]
    fn the_sheet_lists_every_super_box_tag() {
        let section = super_box_section();
        for tag in BoxMode::ALL.into_iter().filter_map(BoxMode::tag) {
            let written =
                |row: &HelpRow| matches!(&row.keys, HelpKeys::Written(words) if *words == tag);
            assert!(section.rows.iter().any(written), "{tag}");
        }
    }

    #[test]
    fn vim_commands_appear_only_in_vim_mode() {
        let config = ShortcutConfig::default();
        let title = LetterMode::Vim.label();
        let has_vim = |mode| {
            shortcut_help_sections(&config.live(|_| false), std::iter::empty(), mode)
                .iter()
                .any(|section| section.title == title)
        };
        assert!(!has_vim(LetterMode::TypeToJump));
        assert!(has_vim(LetterMode::Vim));
    }
}
