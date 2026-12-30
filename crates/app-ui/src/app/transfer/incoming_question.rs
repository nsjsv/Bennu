//! 别人发来的、要当场答的一问：收不收文件，看收到的一段文字。
//!
//! 设置、LocalSend 这些小窗口都挂在主窗口上面，开着时主窗口里的框会被它们盖住，对方那边等不到回答。所以开着小窗口
//! 就画在最上面那个小窗口里，没有才画在主窗口里；两边画的是同一份。

use std::sync::Arc;

use bennu_theme::file_icons::FileIconStyle;
use local_send::{DeviceInfo, Verification};

use super::super::FileBrowser;
use super::{
    IncomingEntry, IncomingStep, MessageTitle, SenderTrust, TransferMessage, VerificationLook,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum IncomingQuestion {
    Files(Box<OfferedFiles>),
    Message(ReceivedText),
}

/// 不是收藏的设备要发文件来。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OfferedFiles {
    pub(crate) session_id: String,
    pub(crate) device: DeviceInfo,
    pub(crate) entries: Arc<[IncomingEntry]>,
    pub(crate) file_count: usize,
    pub(crate) add_to_favorites: bool,
    pub(crate) step: IncomingStep,
    pub(crate) verification: Option<Verification>,
    pub(crate) trust: SenderTrust,
    pub(crate) look: VerificationLook,
    pub(crate) file_icons: FileIconStyle,
    pub(crate) dark: bool,
}

/// 收到（或者从记录里再打开）的一段文字，后面还排着 `queued` 条。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReceivedText {
    pub(crate) title: MessageTitle,
    pub(crate) text: Arc<str>,
    pub(crate) copied: bool,
    pub(crate) queued: usize,
}

impl IncomingQuestion {
    /// 按 Esc：对照那一步退回，要收文件的算拒绝，文字关掉。
    pub(crate) fn dismissal(&self) -> TransferMessage {
        match self {
            Self::Files(_) => TransferMessage::IncomingDismissed,
            Self::Message(_) => TransferMessage::IncomingMessageClosed,
        }
    }
}

impl FileBrowser {
    /// 现在要答的那一问。收文件的有时限，排在文字前面。
    pub(crate) fn incoming_question(&self) -> Option<IncomingQuestion> {
        if let Some(incoming) = self.incoming_transfers.front() {
            return Some(IncomingQuestion::Files(Box::new(OfferedFiles {
                session_id: incoming.session_id.clone(),
                device: incoming.device.clone(),
                entries: Arc::clone(&incoming.entries),
                file_count: incoming.file_count,
                add_to_favorites: incoming.add_to_favorites,
                step: incoming.step,
                verification: incoming.verification.clone(),
                trust: self.sender_trust(&incoming.device),
                look: self.verification_look,
                file_icons: self.user_config.file_icon_style,
                dark: self.is_dark(),
            })));
        }
        let message = self.incoming_messages.front()?;
        Some(IncomingQuestion::Message(ReceivedText {
            title: message.title.clone(),
            text: Arc::clone(&message.text),
            copied: message.copied,
            queued: self.incoming_messages.len() - 1,
        }))
    }

    /// 要在主窗口里答的那一问：开着小窗口时在小窗口里，主窗口不拦着。
    pub(in crate::app) fn main_window_question(&self) -> Option<IncomingQuestion> {
        match self.open_side_windows().is_empty() {
            true => self.incoming_question(),
            false => None,
        }
    }
}
