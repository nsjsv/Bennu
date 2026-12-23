//! 编辑标签：现有的标签一个一块（圆点是颜色，点它下面摆出七种颜色可换；部分文件有的写明；能去掉），下面的
//! 输入框加新标签，框前的圆点先挑好它的颜色，再下面是已知标签的补全。「完成」时一次写进全部文件。

use bennu_theme::icons::IconSymbol;
use file_core::TagColor;
use tondo_ui::{
    button, chip, column, gathering, icon_button, row, space, text, text_input, tooltip, wrap,
    Align, Element, TextSize, Tone,
};

use super::dialogs::actions;
use super::MainShell;
use crate::app::asks::path_name;
use crate::app::tags::{EditorColorTarget, TagEditorState, TagMessage, TagPresence};
use crate::model::Message;
use crate::tondo_theme::tag_dot;

pub(super) fn tag_editor(shell: &MainShell, editor: &TagEditorState) -> Element<MainShell> {
    let shown = editor.shown();
    let mut list: Vec<Element<MainShell>> = Vec::new();
    match shown {
        None => list.push(muted(tr!("Reading tags..."))),
        Some(shown) if shown.none_can_hold_tags() => {
            list.push(
                text(tr!("This location can't store tags"))
                    .tone(Tone::Danger)
                    .into(),
            );
        }
        Some(shown) if shown.counts.is_empty() => list.push(muted(tr!("No tags yet"))),
        Some(shown) => {
            for (tag, presence) in shown.rows() {
                let target = EditorColorTarget::Tag(tag.clone());
                let removed = tag.clone();
                let mut line = vec![
                    color_chip(tag.name.as_str().to_owned(), tag.color, target.clone()),
                    space(tondo_ui::fill(), 0).into(),
                ];
                if presence == TagPresence::Some {
                    line.push(muted(tr!("Some items")));
                }
                line.push(
                    tooltip(
                        icon_button(shell.pictures.symbol(IconSymbol::Close)).on_press(
                            move |shell: &mut MainShell| {
                                send(shell, TagMessage::EditorTagRemoved(removed.clone()));
                            },
                        ),
                        tr!("Remove"),
                    )
                    .into(),
                );
                let line = Element::from(row(line).gap(6.0).align(Align::Center));
                list.push(line.key(&target));
                if editor.colors_open_at(&target) {
                    list.push(color_choices(tag.color, target.clone()).key(("颜色", target)));
                }
            }
        }
    }

    let typed = editor.typed_tag_color();
    let input = editor.input.clone();
    let mut adding: Vec<Element<MainShell>> = vec![row![
        color_chip(String::new(), typed, EditorColorTarget::Typed),
        text_input(editor.input.as_str())
            .placeholder(tr!("Add a tag"))
            .focused(true)
            .on_change(|shell: &mut MainShell, input| {
                send(shell, TagMessage::EditorInputChanged(input));
            })
            .on_submit(move |shell: &mut MainShell| {
                send(shell, TagMessage::EditorTagAdded(input.clone()));
            })
            .width(tondo_ui::fill()),
    ]
    .gap(6.0)
    .align(Align::Center)
    .into()];
    if editor.colors_open_at(&EditorColorTarget::Typed) {
        adding.push(color_choices(typed, EditorColorTarget::Typed).key("颜色"));
    }
    if let Some(problem) = &editor.input_error {
        adding.push(Element::from(text(problem.clone()).tone(Tone::Danger)).key("出错"));
    }
    let suggestions: Vec<Element<MainShell>> = editor
        .suggestions()
        .into_iter()
        .map(|tag| {
            let chosen = tag.clone();
            chip(tag.name.as_str().to_owned(), false)
                .dot(tag_dot(tag.color))
                .on_toggle(move |shell: &mut MainShell, _| {
                    send(shell, TagMessage::EditorSuggestionChosen(chosen.clone()));
                })
                .into()
        })
        .collect();
    if !suggestions.is_empty() {
        adding.push(Element::from(wrap(suggestions).gap(4.0)).key("补全"));
    }

    let subtitle = match editor.targets.as_slice() {
        [single] => path_name(single),
        targets => tr!("%1 items", targets.len()),
    };
    let can_confirm = shown.is_some_and(|shown| !shown.none_can_hold_tags());
    let mut done = button(tr!("Done")).primary();
    if can_confirm {
        done = done.on_press(|shell: &mut MainShell| send(shell, TagMessage::EditorConfirmed));
    }
    column![
        column![
            text(tr!("Tags")).size(TextSize::Title),
            text(subtitle).size(TextSize::Caption).tone(Tone::Muted),
        ]
        .gap(4.0),
        gathering(list).gap(2.0),
        gathering(adding).gap(6.0),
        space(0, 4),
        actions(vec![
            button(tr!("Cancel"))
                .plain()
                .on_press(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating))
                .into(),
            done.into(),
        ]),
    ]
    .gap(12.0)
    .into()
}

/// 带颜色点的一块：点它在下面摆出七种颜色（再点收起）。
fn color_chip(label: String, color: TagColor, target: EditorColorTarget) -> Element<MainShell> {
    chip(label, false)
        .dot(tag_dot(color))
        .on_toggle(move |shell: &mut MainShell, _| {
            send(shell, TagMessage::EditorColorsToggled(target.clone()));
        })
        .into()
}

/// 七种颜色，现在的那个选着。
fn color_choices(current: TagColor, target: EditorColorTarget) -> Element<MainShell> {
    let choices = TagColor::ALL
        .into_iter()
        .map(|color| {
            let target = target.clone();
            chip(String::new(), color == current)
                .dot(tag_dot(color))
                .on_toggle(move |shell: &mut MainShell, _| {
                    send(shell, TagMessage::EditorColorChosen(target.clone(), color));
                })
                .into()
        })
        .collect();
    row![space(28, 0), wrap(choices).gap(4.0)].into()
}

fn send(shell: &mut MainShell, message: TagMessage) {
    shell.dispatch(Message::Tags(message));
}

fn muted(line: String) -> Element<MainShell> {
    text(line).tone(Tone::Muted).into()
}
