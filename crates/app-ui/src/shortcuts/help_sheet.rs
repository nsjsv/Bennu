//! F1 快捷键一览的内容：用户当前实际的键（改过的就是改后的），加上绑了键的动作、固定键、
//! vim 命令和预览窗口里的键。视图只负责排版。

use super::action::{ShortcutAction, ShortcutGroup};
use super::key_press::KeyPress;
use super::keymap::{LiveKeymap, ShortcutTarget};
use super::letter_layer::LetterMode;
use crate::actions::ActionId;
use crate::super_box::BoxMode;

pub(crate) struct HelpSection {
    pub(crate) title: String,
    pub(crate) rows: Vec<HelpRow>,
}

pub(crate) struct HelpRow {
    pub(crate) keys: String,
    pub(crate) label: String,
}

fn row(keys: impl Into<String>, label: String) -> HelpRow {
    HelpRow {
        keys: keys.into(),
        label,
    }
}

fn labels(actions: &[ShortcutAction]) -> String {
    actions
        .iter()
        .map(|action| action.label())
        .collect::<Vec<_>>()
        .join(" / ")
}

fn key_labels(keys: &[KeyPress]) -> String {
    if keys.is_empty() {
        return "—".to_owned();
    }
    keys.iter()
        .map(KeyPress::display_label)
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
        let entry = row(key_labels(&keymap.keys(action)), action.label());
        match groups.last_mut() {
            Some((group, rows)) if *group == action.group() => rows.push(entry),
            _ => groups.push((action.group(), vec![entry])),
        }
    }
    for (group, mut rows) in groups {
        if group == ShortcutGroup::Terminal {
            rows.push(row(
                "Ctrl+Shift+C / Ctrl+Shift+V",
                labels(&[ShortcutAction::Copy, ShortcutAction::Paste]),
            ));
        }
        sections.push(HelpSection {
            title: group.label(),
            rows,
        });
    }
    let action_rows = actions
        .into_iter()
        .filter_map(|(id, name)| {
            let keys = keymap.keys(ShortcutTarget::Action(id));
            (!keys.is_empty()).then(|| row(key_labels(&keys), name.to_owned()))
        })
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
        row("↑ ↓ ← →", tr!("Move the cursor")),
        row("Home / End", tr!("First / last item")),
        row("PgUp / PgDn", tr!("Previous / next page")),
        row(tr!("Shift + movement key"), tr!("Extend the selection")),
        row("Esc", tr!("Close the top layer, then clear the selection")),
        row("Alt+1…9", tr!("Go to tab 1…9 (9 is the last one)")),
    ];
    if letter_mode == LetterMode::TypeToJump {
        rows.push(row(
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
            row("h j k l", tr!("Move the cursor")),
            row("J / K", tr!("Extend down / up")),
            row("gg / G", tr!("First / last item")),
            row("H / L", labels(&[A::NavigateBack, A::NavigateForward])),
            row("o", A::OpenSelected.label()),
            row("y / x / p", labels(&[A::Copy, A::Cut, A::Paste])),
            row("d / D", labels(&[A::Delete, A::DeletePermanently])),
            row("r", A::RenameSelected.label()),
            row("a / A", labels(&[A::NewFile, A::NewFolder])),
            row("u / U", labels(&[A::Undo, A::Redo])),
            row("v", tr!("Range selection (v again or Esc leaves it)")),
            row(".", A::ToggleHiddenFiles.label()),
            row("/", tr!("Jump to a name (Enter finishes)")),
            row("n / N", tr!("Next / previous match")),
            row("s", A::Search.label()),
            row("t / q", labels(&[A::NewTab, A::CloseTab])),
            row("gt / gT  1…9", tr!("Switch tabs")),
            row("cc", A::CopyPath.label()),
            row("gh", A::NavigateHome.label()),
        ],
    }
}

fn super_box_section() -> HelpSection {
    let mut rows = vec![
        row("Tab", tr!("Complete, or list the modes in an empty box")),
        row("→", tr!("Take the faded suggestion")),
        row("Shift+Tab", tr!("Next mode")),
    ];
    let tagged = |mode: BoxMode| mode.tag().map(|tag| row(tag, mode.prompt()));
    rows.extend(BoxMode::ALL.into_iter().filter_map(tagged));
    rows.extend([
        row("/  ~", tr!("Also starts a path")),
        row(
            tr!("type: time: size: tag:"),
            tr!("Narrow down the files, like type:images size:>10m"),
        ),
        row(
            "{n} {name} {stem} {ext}",
            tr!("In a new name: number, old name, old name without extension, extension"),
        ),
        row("$@", tr!("The selected items in a command ($argv in fish)")),
        row(
            tr!("*.mp4 | action"),
            tr!("Run an action on the matching files"),
        ),
        row(
            "Ctrl+Enter",
            tr!("Open the search page, or run the command in the terminal panel"),
        ),
        row("Ctrl+S", tr!("Save as a smart folder or an action")),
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
                row("← / →", tr!("Previous / next picture")),
                row("+ / - / 0 / 1", tr!("Zoom in / out / fit / actual size")),
                row("i", tr!("Show or hide details")),
            ],
        },
        HelpSection {
            title: tr!("Audio and Video Preview"),
            rows: vec![
                row("Enter", tr!("Play or pause")),
                row("← / →", tr!("Back / forward (Shift goes farther)")),
                row("↑ / ↓", tr!("Volume up / down")),
                row("f", tr!("Full screen")),
                row("i", tr!("Show or hide details")),
            ],
        },
        HelpSection {
            title: tr!("Document Preview"),
            rows: vec![
                row("PgUp / PgDn", tr!("Previous / next page")),
                row("Home / End", tr!("Start / end")),
                row("+ / - / 0", tr!("Zoom in / out / fit width")),
                row("Ctrl+F", tr!("Find")),
                row("F3 / Shift+F3", tr!("Next / previous match")),
                row("Ctrl+C", ShortcutAction::Copy.label()),
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::KeyPress;
    use crate::shortcuts::ShortcutConfig;

    fn find_row<'a>(sections: &'a [HelpSection], label: &str) -> Option<&'a HelpRow> {
        sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| row.label == label)
    }

    #[test]
    fn the_sheet_shows_the_keys_the_user_set() {
        let mut config = ShortcutConfig::default();
        let default = shortcut_help_sections(
            &config.live(|_| false),
            std::iter::empty(),
            LetterMode::TypeToJump,
        );
        assert_eq!(
            find_row(&default, &ShortcutAction::Redo.label()).map(|row| row.keys.as_str()),
            Some("Ctrl+Shift+Z / Ctrl+Y")
        );

        config.set_keys(ShortcutAction::Redo, vec![KeyPress::ctrl('R')]);
        config.set_keys(ShortcutAction::RenameSelected, Vec::new());
        let changed = shortcut_help_sections(
            &config.live(|_| false),
            std::iter::empty(),
            LetterMode::TypeToJump,
        );
        assert_eq!(
            find_row(&changed, &ShortcutAction::Redo.label()).map(|row| row.keys.as_str()),
            Some("Ctrl+R")
        );
        assert_eq!(
            find_row(&changed, &ShortcutAction::RenameSelected.label())
                .map(|row| row.keys.as_str()),
            Some("—")
        );
    }

    #[test]
    fn the_sheet_lists_every_super_box_tag() {
        let section = super_box_section();
        for tag in BoxMode::ALL.into_iter().filter_map(BoxMode::tag) {
            assert!(section.rows.iter().any(|row| row.keys == tag), "{tag}");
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
