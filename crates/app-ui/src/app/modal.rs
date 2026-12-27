//! 盖在主窗口上、要用户先答的那个框：一次只有一个，哪个先问在这里定，界面照它画。

use super::admin_folders::AdminOpenPrompt;
use super::archive_extraction::ArchiveExtractionState;
use super::archive_member_password::ArchiveMemberPasswordState;
use super::network_address::NetworkAddressOpen;
use super::space_shortage::SpaceShortagePrompt;
use super::tags::{TagDeletion, TagEditorState};
use super::transfer::{IncomingMessage, IncomingTransferConfirmation};
use super::FileBrowser;
use crate::commands::OfferedProgram;
use crate::model::{
    AdvancedNewFolderState, BatchRenameState, DestructiveActionConfirmation, FileDropPrompt,
    TransferConflictState,
};
use crate::network_connections::NetworkConnectionEditorState;

pub(crate) enum Modal<'a> {
    Destructive(&'a DestructiveActionConfirmation),
    /// 接收确认有 30 秒时限，排在收到的文字前面。
    IncomingTransfer(&'a IncomingTransferConfirmation),
    /// 最前面那条收到的文字，后面还排着几条。
    IncomingMessage(&'a IncomingMessage, usize),
    ManyOpenings(&'a desktop_linux::DefaultOpenings),
    RunProgram(&'a OfferedProgram),
    AdminOpen(&'a AdminOpenPrompt),
    FileDrop(&'a FileDropPrompt),
    TransferConflict(&'a TransferConflictState),
    ArchiveExtraction(&'a ArchiveExtractionState),
    ArchiveMemberPassword(&'a ArchiveMemberPasswordState),
    NetworkAddress(&'a NetworkAddressOpen),
    SpaceShortage(&'a SpaceShortagePrompt),
    EncryptedUnlock(&'a bennu_sidebar::EncryptedUnlock),
    BatchRename(&'a BatchRenameState),
    TagDeletion(&'a TagDeletion),
    /// 不压暗背后，画成浮窗。
    TagEditor(&'a TagEditorState),
    AdvancedNewFolder(&'a AdvancedNewFolderState),
    NetworkConnectionEditor(&'a NetworkConnectionEditorState),
}

impl FileBrowser {
    /// 现在要先答的那个框。
    pub(crate) fn modal(&self) -> Option<Modal<'_>> {
        [
            self.destructive_action_confirmation
                .as_ref()
                .map(Modal::Destructive),
            self.incoming_transfers.front().map(Modal::IncomingTransfer),
            self.incoming_messages
                .front()
                .map(|message| Modal::IncomingMessage(message, self.incoming_messages.len() - 1)),
            self.many_openings.as_ref().map(Modal::ManyOpenings),
            self.offered_program.as_ref().map(Modal::RunProgram),
            self.admin_open_prompt.as_ref().map(Modal::AdminOpen),
            self.file_drop_prompt.as_ref().map(Modal::FileDrop),
            self.transfer_conflict.as_ref().map(Modal::TransferConflict),
            self.archive_extraction
                .as_ref()
                .map(Modal::ArchiveExtraction),
            self.archive_member_password
                .as_ref()
                .map(Modal::ArchiveMemberPassword),
            self.network_address.as_ref().map(Modal::NetworkAddress),
            self.space_shortage.front().map(Modal::SpaceShortage),
            self.encrypted_unlock.as_ref().map(Modal::EncryptedUnlock),
            self.batch_rename.as_ref().map(Modal::BatchRename),
            self.main_window_tag_deletion().map(Modal::TagDeletion),
            self.tag_editor.as_ref().map(Modal::TagEditor),
            self.advanced_new_folder
                .as_ref()
                .map(Modal::AdvancedNewFolder),
            self.network_connection_editor
                .as_ref()
                .map(Modal::NetworkConnectionEditor),
        ]
        .into_iter()
        .flatten()
        .next()
    }

    /// 在主窗口里删标签前的那一问；设置里删的在设置窗口里问。
    pub(super) fn main_window_tag_deletion(&self) -> Option<&TagDeletion> {
        let deletion = self.tag_deletion.as_ref();
        deletion.filter(|deletion| deletion.surface.in_main_window())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::Modal;
    use crate::app::FileBrowser;
    use crate::config::default_user_config;
    use crate::model::{DestructiveActionConfirmation, FileDropPrompt};

    /// 一次只问一个，先问删掉回不来的：两个都在等时，答完前一个才轮到后一个。
    #[test]
    fn one_question_at_a_time_the_irreversible_one_first() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.file_drop_prompt = Some(FileDropPrompt {
            paste_directory: PathBuf::from("/workspace"),
            access: desktop_linux::FileAccess::Own,
            paths: vec![PathBuf::from("/elsewhere/a")],
        });
        browser.destructive_action_confirmation = Some(DestructiveActionConfirmation::EmptyTrash);
        assert!(matches!(browser.modal(), Some(Modal::Destructive(_))));

        browser.destructive_action_confirmation = None;
        assert!(matches!(browser.modal(), Some(Modal::FileDrop(_))));

        browser.file_drop_prompt = None;
        assert!(browser.modal().is_none());
    }

    /// 弹着的框底下还有一个在等：Esc 关的是看得见的，不是底下的。
    #[test]
    fn dismissing_closes_the_question_on_screen() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.file_drop_prompt = Some(FileDropPrompt {
            paste_directory: PathBuf::from("/workspace"),
            access: desktop_linux::FileAccess::Own,
            paths: vec![PathBuf::from("/elsewhere/a")],
        });
        browser.shortcut_help_open = true;
        browser.destructive_action_confirmation = Some(DestructiveActionConfirmation::EmptyTrash);

        drop(browser.dismiss_floating());
        assert!(matches!(browser.modal(), Some(Modal::FileDrop(_))));
        assert!(browser.shortcut_help_open);
        drop(browser.dismiss_floating());
        assert!(browser.modal().is_none() && browser.shortcut_help_open);
        drop(browser.dismiss_floating());
        assert!(!browser.shortcut_help_open);
    }
}
