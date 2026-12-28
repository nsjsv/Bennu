//! 编辑启动器里会多会少的几样：一个个能删的小块、分类、快捷操作、别的键。

use bennu_theme::icons::IconSymbol;
use desktop_linux::LauncherList;
use tondo_ui::{
    button, chip, column, fill, gathering, icon_button, row, tag, text_input, tooltip, wrap, Align,
    Edges, Element,
};

use super::convert::{card, Row};
use super::launcher_editor::{edited, line, pick, picked, stacked_row, submit};
use super::MainShell;
use crate::app::icon_picker::IconUse;
use crate::app::launcher_editing::{LauncherEdit, LauncherEditing, LauncherField, LauncherPick};
use crate::model::Message;

const PIECE_GAP: f32 = 6.0;

/// 规范登记的大类：程序列表按它们分组。
fn main_categories() -> [(&'static str, String); 13] {
    [
        ("Network", tr!("Internet")),
        ("Office", tr!("Office")),
        ("Graphics", tr!("Pictures and Drawing")),
        ("AudioVideo", tr!("Sound and Video")),
        ("Audio", tr!("Audio")),
        ("Video", tr!("Video")),
        ("Game", tr!("Games")),
        ("Development", tr!("Programming")),
        ("Education", tr!("Education")),
        ("Science", tr!("Science")),
        ("Utility", tr!("Accessories")),
        ("Settings", tr!("Settings")),
        ("System", tr!("System Tools")),
    ]
}

/// 上面打字加，下面一个一块。框空着时按回车是保存，按退格去掉最后一块。
pub(super) fn entries(
    editing: &LauncherEditing,
    list: LauncherList,
    hint: String,
) -> Element<MainShell> {
    listed(editing, list, hint, &editing.launcher[list])
}

/// 大类点一下就选上、去掉；别的分类打字加。
pub(super) fn categories(editing: &LauncherEditing) -> Element<MainShell> {
    let list = LauncherList::Categories;
    let chosen = &editing.launcher[list];
    let main = main_categories();
    let chips = main.iter().map(|(category, label)| {
        let category = (*category).to_owned();
        chip(label.as_str(), chosen.contains(&category))
            .on_toggle(move |shell: &mut MainShell, on| {
                let edit = match on {
                    true => LauncherEdit::Added,
                    false => LauncherEdit::Removed,
                };
                shell.dispatch(edited(edit(list, category.clone())));
            })
            .into()
    });
    let chips = wrap(chips.collect()).gap(PIECE_GAP);
    let others: Vec<String> = chosen
        .iter()
        .filter(|category| main.iter().all(|(known, _)| known != category))
        .cloned()
        .collect();
    let others = listed(editing, list, tr!("Another category"), &others);
    column![chips, others].gap(8.0).into()
}

fn listed(
    editing: &LauncherEditing,
    list: LauncherList,
    hint: String,
    pieces: &[String],
) -> Element<MainShell> {
    let nothing_typed = editing.typed(list).trim().is_empty();
    let mut typing = text_input(editing.typed(list))
        .placeholder(hint)
        .on_change(move |shell: &mut MainShell, typed| {
            shell.dispatch(edited(LauncherEdit::Typed(list, typed)));
        })
        .on_submit(move |shell: &mut MainShell| match nothing_typed {
            true => submit(shell),
            false => shell.dispatch(edited(LauncherEdit::TypingFinished(list))),
        })
        .width(fill());
    if let Some(last) = pieces.last().cloned() {
        typing = typing.on_backspace_when_empty(move |shell: &mut MainShell| {
            shell.dispatch(edited(LauncherEdit::Removed(list, last.clone())));
        });
    }
    let mut parts = vec![Element::from(typing)];
    if !pieces.is_empty() {
        let pieces = pieces.iter().map(|piece| {
            let removed = piece.clone();
            Element::from(tag(piece.as_str()).on_remove(move |shell: &mut MainShell| {
                shell.dispatch(edited(LauncherEdit::Removed(list, removed.clone())));
            }))
            .key(piece)
        });
        parts.push(Element::from(wrap(pieces.collect()).gap(PIECE_GAP)).key("块"));
    }
    gathering(parts).gap(8.0).into()
}

/// 右键图标时多出来的几项：每项名字、命令、图标，能删；末尾加一项。
pub(super) fn shortcuts(shell: &MainShell, editing: &LauncherEditing) -> Element<MainShell> {
    let rows = editing.launcher.shortcuts.iter().map(|shortcut| {
        let id = shortcut.id().to_owned();
        let removed = id.clone();
        let remove = icon_button(shell.pictures.symbol(IconSymbol::Close)).on_press(
            move |shell: &mut MainShell| {
                shell.dispatch(edited(LauncherEdit::ShortcutRemoved(removed.clone())));
            },
        );
        let name = LauncherField::ShortcutName(id.clone());
        let command = LauncherField::ShortcutCommand(id.clone());
        let icon = LauncherField::ShortcutIcon(id.clone());
        let lines = column![
            row![
                line(&shortcut.name, &tr!("Name"), name),
                tooltip(remove, tr!("Remove")),
            ]
            .gap(6.0)
            .align(Align::Center),
            picked(
                line(&shortcut.command, &tr!("Command"), command),
                pick(LauncherPick::ShortcutProgram(id.clone())),
            ),
            picked(
                line(&shortcut.icon, &tr!("Icon"), icon),
                Message::IconPickerRequested(IconUse::LauncherShortcut(id.clone())),
            ),
        ];
        let lines = lines.gap(6.0).padding(Edges::symmetric(8.0, 0.0));
        (id, lines.width(fill()).into())
    });
    let add = button(tr!("Add")).on_press(|shell: &mut MainShell| {
        shell.dispatch(edited(LauncherEdit::ShortcutAdded));
    });
    let add = column![add].padding(Edges::symmetric(8.0, 0.0));
    let mut rows: Vec<Row> = rows.collect();
    rows.push(("加一项".to_owned(), add.into()));
    card(tr!("When Its Icon Is Right-Clicked"), rows)
}

/// 规范里没有的键（各个桌面自己加的），照文件里写的样子改；清空就是去掉这个键。
pub(super) fn other_keys(editing: &LauncherEditing) -> Option<Element<MainShell>> {
    let rows = editing.launcher.others.iter().map(|other| {
        let into = LauncherField::Other(other.key.clone());
        stacked_row(other.key.clone(), None, line(&other.value, "", into))
    });
    let rows: Vec<Row> = rows.collect();
    (!rows.is_empty()).then(|| card(tr!("Other"), rows))
}
