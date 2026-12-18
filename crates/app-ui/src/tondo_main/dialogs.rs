//! 盖在主窗口上的对话框：一次一个，哪个先问照 iced 版的先后。文字和 iced 版同一份，按了发的消息也一样。
//! 对话框一直在描述里（关的时候要缩回去），没有要问的就是空的。

use bennu_preview::entry_icons::path_entry_icon;
use file_core::FileKind;
use tondo_ui::{
    button, checkbox, column, dialog, fill, row, space, text, Align, Element, TextSize, Tone,
};

use super::MainShell;
use crate::model::{
    DestructiveActionConfirmation, Message, TransferConflictChoice, TransferConflictMetadata,
    TransferConflictState,
};
use crate::view::{
    conflict_modified_label, conflict_section_title, conflict_size_label, conflict_title,
    destructive_action_wording, ConflictFileSectionKind,
};

const WIDTH: f32 = 440.0;
const CONFLICT_WIDTH: f32 = 560.0;
const CONFLICT_ICON: f32 = 48.0;

pub(super) fn dialogs(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let asking = if let Some(confirmation) = &browser.destructive_action_confirmation {
        Some((
            destructive(confirmation),
            WIDTH,
            Message::DestructiveActionCanceled,
        ))
    } else if let Some(conflict) = &browser.transfer_conflict {
        transfer_conflict(shell, conflict).map(|content| {
            (
                content,
                CONFLICT_WIDTH,
                Message::TransferConflictCancelRequested,
            )
        })
    } else {
        None
    };
    let Some((content, width, dismiss)) = asking else {
        return dialog(None).into();
    };
    // Esc 是不做了。
    dialog(Some(content))
        .width(width)
        .on_dismiss(move |shell: &mut MainShell| shell.dispatch(dismiss.clone()))
        .into()
}

/// 删了回不来的确认。回车不算确认：默认的是取消，确认要点那个红按钮。
fn destructive(confirmation: &DestructiveActionConfirmation) -> Element<MainShell> {
    let (title, body, confirm) = destructive_action_wording(confirmation);
    column![
        text(title).size(TextSize::Title),
        text(body).tone(Tone::Muted),
        space(0, 4),
        actions(vec![
            button(tr!("Cancel"))
                .plain()
                .on_press(|shell: &mut MainShell| {
                    shell.dispatch(Message::DestructiveActionCanceled);
                })
                .into(),
            button(confirm)
                .danger()
                .on_press(|shell: &mut MainShell| {
                    shell.dispatch(Message::DestructiveActionConfirmed);
                })
                .into(),
        ]),
    ]
    .gap(10.0)
    .into()
}

/// 复制、移动时同名的：留哪个，还有几个，后面的照这样办不办。
fn transfer_conflict(
    shell: &MainShell,
    state: &TransferConflictState,
) -> Option<Element<MainShell>> {
    let conflict = state.current_conflict()?;
    let mut heading = vec![Element::from(
        text(conflict_title(conflict)).size(TextSize::Title),
    )];
    // 还有别的冲突时写「第几个 / 一共几个」。
    if state.conflicts.len() > 1 {
        heading.push(
            text(format!(
                "{} / {}",
                state.current_index + 1,
                state.conflicts.len()
            ))
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into(),
        );
    }
    let choice = |label: String, choice: TransferConflictChoice| -> Element<MainShell> {
        button(label)
            .on_press(move |shell: &mut MainShell| {
                shell.dispatch(Message::TransferConflictChoiceSelected(choice));
            })
            .into()
    };
    let mut buttons = vec![
        button(tr!("Cancel"))
            .plain()
            .on_press(|shell: &mut MainShell| {
                shell.dispatch(Message::TransferConflictCancelRequested);
            })
            .into(),
        choice(tr!("Skip"), TransferConflictChoice::Skip),
        choice(tr!("Keep Both"), TransferConflictChoice::KeepBoth),
        choice(tr!("Replace"), TransferConflictChoice::Replace),
    ];
    // 「合并」只在两头都是文件夹时有。
    if conflict.can_merge() {
        buttons.push(choice(tr!("Merge"), TransferConflictChoice::Merge));
    }
    Some(
        column![
            tondo_ui::column(heading).gap(4.0),
            side(
                shell,
                ConflictFileSectionKind::Existing,
                &conflict.target_metadata,
                &conflict.target,
            ),
            side(
                shell,
                ConflictFileSectionKind::Incoming,
                &conflict.source_metadata,
                &conflict.source,
            ),
            checkbox(
                tr!("Apply this action to all files and folders"),
                state.apply_to_all,
            )
            .on_toggle(|shell: &mut MainShell, _| {
                shell.dispatch(Message::TransferConflictApplyToAllToggled);
            }),
            space(0, 4),
            actions(buttons),
        ]
        .gap(14.0)
        .into(),
    )
}

/// 冲突的一边：在哪、多大、什么时候改的。
fn side(
    shell: &MainShell,
    kind: ConflictFileSectionKind,
    metadata: &TransferConflictMetadata,
    path: &std::path::Path,
) -> Element<MainShell> {
    let file_kind = match metadata.is_directory {
        true => FileKind::Directory,
        false => FileKind::File,
    };
    let browser = &shell.browser;
    let icon = path_entry_icon(browser.user_config().file_icon_style, file_kind, path);
    column![
        text(conflict_section_title(kind, metadata, path)).size(TextSize::Heading),
        row![
            shell
                .pictures
                .entry_icon(icon, browser.is_dark(), CONFLICT_ICON),
            column![
                text(conflict_size_label(metadata)).tone(Tone::Muted),
                text(conflict_modified_label(metadata.modified)).tone(Tone::Muted),
            ]
            .gap(3.0)
            .width(fill()),
        ]
        .gap(12.0)
        .align(Align::Center),
    ]
    .gap(8.0)
    .into()
}

/// 对话框底下一排按钮，靠右。
fn actions(buttons: Vec<Element<MainShell>>) -> Element<MainShell> {
    let mut all = vec![Element::from(space(fill(), 0))];
    all.extend(buttons);
    row(all).gap(8.0).into()
}
