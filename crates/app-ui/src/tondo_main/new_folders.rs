//! 高级新建文件夹：一次建好几个——每行一个名字（`a/b` 是一串嵌套的），或者前缀加编号；下面预览最后建出来的名字
//! （和已有的重名时自动错开的淡一点，建不了的标红、写原因）。可以把选中的移进第一个新文件夹。「创建」旁边的箭头
//! 是建完进去、在新标签里进去。

use tondo_ui::{
    button, checkbox, column, container, fill, gathering, icon_button, menu_button, menu_item,
    reveal, row, scroll, segmented, space, text, text_area, text_input, tooltip, Align, Element,
    MenuItem, TextSize, Tone,
};

use bennu_theme::icons::IconSymbol;

use super::dialogs::actions;
use super::MainShell;
use crate::model::{
    invalid_entry_name_label, AdvancedNewFolderMessage, AdvancedNewFolderMode,
    AdvancedNewFolderState, CreatedEntryAfter, Message, PlannedFolderStatus,
};

pub(super) const WIDTH: f32 = 480.0;
const PREVIEW_HEIGHT: f32 = 160.0;

pub(super) fn new_folders(shell: &MainShell, state: &AdvancedNewFolderState) -> Element<MainShell> {
    let modes = [
        AdvancedNewFolderMode::NameList,
        AdvancedNewFolderMode::Numbered,
    ];
    let mode = segmented(
        [tr!("Name list"), tr!("Numbered")],
        modes
            .iter()
            .position(|mode| *mode == state.mode)
            .expect("只有这两种"),
    )
    .on_select(move |shell: &mut MainShell, index| {
        shell.dispatch(send(AdvancedNewFolderMessage::ModeSelected(modes[index])));
    });
    let editor: Element<MainShell> = match state.mode {
        AdvancedNewFolderMode::NameList => {
            container(text_area(state.draft.as_str()).focused(true).on_change(
                |shell: &mut MainShell, draft| {
                    shell.dispatch(send(AdvancedNewFolderMessage::DraftChanged(draft)));
                },
            ))
            .named(tr!("Name list"))
            .into()
        }
        AdvancedNewFolderMode::Numbered => row![
            number(
                tr!("Prefix"),
                &state.prefix,
                AdvancedNewFolderMessage::PrefixChanged
            ),
            number(
                tr!("Start"),
                &state.start_number,
                AdvancedNewFolderMessage::StartNumberChanged
            ),
            number(
                tr!("Count"),
                &state.count,
                AdvancedNewFolderMessage::CountChanged
            ),
        ]
        .gap(8.0)
        .into(),
    };
    let mut body = vec![Element::from(mode), editor.key(state.mode)];
    if !state.gather_sources.is_empty() {
        body.push(
            checkbox(
                tr!("Move selected items into the first folder"),
                state.gather,
            )
            .on_toggle(|shell: &mut MainShell, gather| {
                shell.dispatch(send(AdvancedNewFolderMessage::GatherToggled(gather)));
            })
            .into(),
        );
    }
    let planned = state.plan_detailed();
    let nothing = planned.is_empty();
    let preview: Element<MainShell> = match nothing {
        true => text(tr!("No folders to create")).tone(Tone::Muted).into(),
        false => scroll(tondo_ui::column(
            planned
                .iter()
                .map(|folder| {
                    let (tone, reason) = match &folder.status {
                        PlannedFolderStatus::AsRequested => (Tone::Text, None),
                        PlannedFolderStatus::AutoRenamed => {
                            (Tone::Muted, Some(tr!("Auto-renamed")))
                        }
                        PlannedFolderStatus::InvalidName(reason) => {
                            (Tone::Danger, Some(invalid_entry_name_label(*reason)))
                        }
                        PlannedFolderStatus::UnreadableParent(error) => (
                            Tone::Danger,
                            Some(format!(
                                "{} {}",
                                tr!("Cannot read the parent folder"),
                                error
                            )),
                        ),
                    };
                    let mut line = vec![Element::from(text(folder.path.clone()).tone(tone))];
                    line.extend(
                        reason.map(|reason| text(reason).size(TextSize::Caption).tone(tone).into()),
                    );
                    row(line).gap(8.0).align(Align::Center).into()
                })
                .collect(),
        ))
        .height(PREVIEW_HEIGHT)
        .into(),
    };
    body.push(
        gathering(vec![
            text(tr!("Folders"))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
            preview.key(nothing),
        ])
        .gap(6.0)
        .into(),
    );
    let can_create = state.can_confirm();
    let mut create = button(tr!("Create")).primary();
    if can_create {
        create = create.on_press(|shell: &mut MainShell| {
            shell.dispatch(send(AdvancedNewFolderMessage::Confirmed));
        });
    }
    let cancel = button(tr!("Cancel"))
        .plain()
        .on_press(|shell: &mut MainShell| {
            shell.dispatch(send(AdvancedNewFolderMessage::Cancel));
        });
    let after = can_create.then(|| {
        let arrow = icon_button(shell.pictures.symbol(IconSymbol::ArrowDown));
        let arrow = tooltip(arrow, tr!("Create"));
        menu_button(arrow, |_: &MainShell| after_creation()).into()
    });
    let cancel = row![cancel, reveal(after).gap(8.0)];
    column![
        text(tr!("Advanced New Folder")).size(TextSize::Title),
        gathering(body).gap(12.0),
        space(0, 4),
        actions(vec![cancel.into(), create.into()]),
    ]
    .gap(12.0)
    .width(fill())
    .into()
}

/// 建完以后：进去，或者在新标签里进去。
fn after_creation() -> Vec<MenuItem<MainShell>> {
    [
        (tr!("Enter after creation"), CreatedEntryAfter::Enter),
        (
            tr!("Open in new tab after creation"),
            CreatedEntryAfter::EnterInNewTab,
        ),
    ]
    .into_iter()
    .map(|(label, after)| {
        menu_item(label).on_press(move |shell: &mut MainShell| {
            shell.dispatch(send(AdvancedNewFolderMessage::ConfirmedWithAfter(after)));
        })
    })
    .collect()
}

/// 编号那一种的一格：上面小字标签，下面输入框。
fn number(
    label: String,
    value: &str,
    changed: fn(String) -> AdvancedNewFolderMessage,
) -> Element<MainShell> {
    let input = text_input(value).on_change(move |shell: &mut MainShell, value| {
        shell.dispatch(send(changed(value)));
    });
    column![
        text(label.as_str())
            .size(TextSize::Caption)
            .tone(Tone::Muted),
        container(input).named(label),
    ]
    .gap(4.0)
    .width(fill())
    .into()
}

fn send(message: AdvancedNewFolderMessage) -> Message {
    Message::AdvancedNewFolder(message)
}
