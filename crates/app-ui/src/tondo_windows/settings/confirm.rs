//! 设置里先问一声再做的事：关索引、强制重启索引服务、恢复默认（预览的一类后缀、一个右键菜单）、删标签。一个确认框：
//! 标题、说清会丢什么、「取消」和红色的确认按钮；Esc、取消关掉，回车确认。等着确认的是哪一个由主窗口记着，
//! 确认、取消的消息不带它。

use tondo_ui::{button, column, dialog, paragraph, space, text, Element, TextSize, Tone};

use crate::app::asks::tag_deletion_notes;
use crate::app::tags::{TagMessage, TagSurface};
use crate::app::FileBrowser;
use crate::dialog_parts::actions;
use crate::model::{IndexPower, Message, SearchServiceRecoveryState, SettingsReset};
use crate::tondo_windows::app::WindowsApp;

/// 开着的确认框问的是什么。
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Confirmation {
    TurnOffIndex,
    ForceRestart,
    /// 预览里某一类的后缀恢复默认（这一类叫什么）。
    PreviewExtensions(String),
    /// 某个右键菜单恢复默认（这个菜单叫什么）。
    ContextMenu(String),
    /// 删一个标签：叫什么、会怎么样。
    TagDeletion {
        name: String,
        notes: Vec<String>,
    },
}

impl Confirmation {
    pub(super) fn of(browser: &FileBrowser) -> Option<Self> {
        let service = &browser.search_service;
        if service.power == IndexPower::ConfirmingTurnOff {
            return Some(Self::TurnOffIndex);
        }
        if service.recovery == SearchServiceRecoveryState::ConfirmingForceRestart {
            return Some(Self::ForceRestart);
        }
        let deletion = browser.tag_deletion.as_ref();
        if let Some(deletion) = deletion.filter(|asked| asked.surface == TagSurface::Settings) {
            return Some(Self::TagDeletion {
                name: deletion.branch.name.as_str().to_owned(),
                notes: tag_deletion_notes(deletion),
            });
        }
        browser.settings_reset.map(|reset| match reset {
            SettingsReset::PreviewExtensions(index) => Self::PreviewExtensions(
                super::preview::kind_title(crate::config::PreviewFileSizeKind::ALL[index]),
            ),
            SettingsReset::ContextMenu(menu) => Self::ContextMenu(menu.label()),
        })
    }

    /// 标题、说明、确认按钮上的字，取消、确认发的消息。
    fn words(&self) -> (String, String, String, Message, Message) {
        let reset = (
            Message::SettingsResetCanceled,
            Message::SettingsResetConfirmed,
        );
        let ((title, body, confirm), (cancel, confirmed)) = match self {
            Self::TurnOffIndex => (
                (
                    tr!("Turn Off Indexing?"),
                    tr!(
                        "The background index service stops and won't start again, and the index built so far is deleted.\n\nWhile indexing is off:\n• Search only looks in the current folder and its subfolders\n• The Super Box, smart folders and “All indexed locations” find nothing\n• The sidebar no longer lists tags, and opening a tag finds no files\n\nTurning it back on builds the index from scratch."
                    ),
                    tr!("Turn Off Indexing"),
                ),
                (
                    Message::SearchIndexTurnOffCanceled,
                    Message::SearchIndexTurnOffConfirmed,
                ),
            ),
            Self::ForceRestart => (
                (
                    tr!("Force Restart Index Service?"),
                    tr!("Current indexing work will stop. Index data and settings will be kept."),
                    tr!("Force Restart"),
                ),
                (
                    Message::SearchServiceForceRestartCanceled,
                    // 恢复流程里第二下就是确认。
                    Message::SearchServiceForceRestartPressed,
                ),
            ),
            Self::PreviewExtensions(kind) => (
                (
                    tr!("Restore Defaults?"),
                    tr!(
                        "%1 goes back to the default list. Extensions you added are removed.",
                        kind
                    ),
                    tr!("Restore defaults"),
                ),
                reset,
            ),
            Self::ContextMenu(menu) => (
                (
                    tr!("Restore Defaults?"),
                    tr!(
                        "%1 goes back to its default order, and hidden items show again.",
                        menu
                    ),
                    tr!("Restore defaults"),
                ),
                reset,
            ),
            Self::TagDeletion { name, notes } => (
                (
                    tr!("Delete the tag “%1”?", name),
                    notes.join("\n"),
                    tr!("Delete"),
                ),
                (
                    Message::Tags(TagMessage::DeletionCanceled),
                    Message::Tags(TagMessage::DeletionConfirmed),
                ),
            ),
        };
        (title, body, confirm, cancel, confirmed)
    }
}

/// 一直在描述里：没在问时关着（关的时候框里照原样淡出去）。
pub(super) fn confirm_dialog(asking: Option<&Confirmation>) -> Element<WindowsApp> {
    let Some((title, body, confirm, cancel, confirmed)) = asking.map(Confirmation::words) else {
        return dialog(None).into();
    };
    let cancel = move |app: &mut WindowsApp| app.send(cancel.clone());
    let confirm_action = move |app: &mut WindowsApp| app.send(confirmed.clone());
    let content = column![
        text(title).size(TextSize::Title),
        paragraph(body).tone(Tone::Muted).width(tondo_ui::fill()),
        space(0, 4),
        actions(vec![
            button(tr!("Cancel"))
                .plain()
                .on_press(cancel.clone())
                .into(),
            button(confirm)
                .danger()
                .on_press(confirm_action.clone())
                .into(),
        ]),
    ]
    .gap(10.0);
    dialog(Some(content.into()))
        .width(460.0)
        .on_dismiss(cancel)
        .on_confirm(confirm_action)
        .into()
}
