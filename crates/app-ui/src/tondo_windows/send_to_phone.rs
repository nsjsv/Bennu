//! 发送到手机窗口：上面一块是发什么 + 扫码下载（二维码、状态、进度），下面是 LocalSend 设备格子，点一下直接
//! 发过去。格子和 LocalSend 窗口同一套，只是没有「按 IP 添加」。

use std::path::PathBuf;

use bennu_theme::icons::IconSymbol;
use tondo_ui::{container, gathering, row, text, Align, Element, TextSize, Tone};

use super::app::{close_button, header_row, WindowsApp, CLOSE_INSET};
use super::devices::DevicesSnapshot;
use super::page::{sheet, Item, Note, SHEET_INSET};
use super::qr::qr_view;
use crate::app::transfer::{DeviceListOwner, TransferMessage, TransferSessionPhase};
use crate::app::FileBrowser;
use crate::formatting::{format_file_size, format_middle_ellipsized_text};
use crate::model::{Message, WindowControlSide};

/// 开多大、最小多大（放大前的逻辑像素）。
pub(super) const DEFAULT_SIZE: (u32, u32) = (440, 620);
pub(super) const MIN_SIZE: (u32, u32) = (360, 440);
const NAME_MAX_CHARS: usize = 36;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SendToPhoneSnapshot {
    /// 「notes.txt」或「notes.txt 等 3 项」。
    summary: String,
    phase: TransferSessionPhase,
    /// 二维码只在服务还开着时给：传完或超时后链接已经没用了。
    offers_code: bool,
    status: String,
    progress: Option<String>,
    devices: DevicesSnapshot,
}

impl SendToPhoneSnapshot {
    /// 发送到手机窗口开着（有扫码下载会话）时那一份。
    pub(crate) fn of(browser: &FileBrowser) -> Option<Self> {
        let session = browser.transfer_session.as_ref()?;
        let status = match session.finished {
            // finished 只会记录终态事件；Connected/Progress 不会进入该槽。
            Some(local_send::QrEvent::TimedOut) => tr!("Transfer timed out"),
            Some(_) => tr!("Transfer finished"),
            None if session.connected => tr!("Connected. Sending files..."),
            None => tr!("Waiting for a phone to scan..."),
        };
        let progress = (session.bytes_sent > 0).then(|| {
            let sent = format_file_size(session.bytes_sent);
            match session.finished {
                Some(_) => tr!("Sent %1", sent),
                None => tr!(
                    "Sent %1 (%2/s)",
                    sent,
                    format_file_size(session.speed_bytes_per_second)
                ),
            }
        });
        Some(Self {
            summary: sending_summary(&session.paths),
            phase: session.phase.clone(),
            offers_code: session.finished.is_none(),
            status,
            progress,
            devices: DevicesSnapshot::of(browser, DeviceListOwner::TransferWindow),
        })
    }

    pub(super) fn symbols(&self) -> impl Iterator<Item = IconSymbol> + '_ {
        self.devices.symbols()
    }

    /// 要画的二维码链接。
    pub(super) fn qr_url(&self) -> Option<&str> {
        let TransferSessionPhase::Ready(links) = &self.phase else {
            return None;
        };
        links
            .chosen
            .filter(|_| self.offers_code)
            .and_then(|index| links.urls.get(index))
            .map(String::as_str)
    }

    pub(super) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let title: Item = text(tr!("Send to Phone")).size(TextSize::Headline).into();
        let header = match app.snapshot.close_side {
            WindowControlSide::Right => {
                header_row(title, vec![close_button()], SHEET_INSET, CLOSE_INSET)
            }
            WindowControlSide::Left => header_row(
                row![close_button(), title]
                    .gap(4.0)
                    .align(Align::Center)
                    .into(),
                Vec::new(),
                CLOSE_INSET,
                CLOSE_INSET,
            ),
        };
        sheet(header, vec![self.session_view(app), self.devices.view(app)])
    }

    /// 发什么 + 扫码下载。
    fn session_view(&self, app: &WindowsApp) -> Item {
        let mut lines: Vec<Item> = vec![text(self.summary.clone()).size(TextSize::Heading).into()];
        match &self.phase {
            TransferSessionPhase::Preparing => {
                let preparing = Note::Hint(tr!("Preparing download link...")).view();
                lines.push(preparing.key("在准备"));
            }
            TransferSessionPhase::Failed(error) => {
                let failed = Note::Error(tr!("Could not start download service")).view();
                lines.push(failed.key("没成"));
                lines.push(Note::Error(error.clone()).view().key("原因"));
            }
            TransferSessionPhase::Ready(links) => {
                if self.offers_code {
                    let code = qr_view(
                        app,
                        links,
                        |url| tr!("Scan the code or open the link on your phone: %1", url),
                        |index| Message::Transfer(TransferMessage::QrAddressSelected(index)),
                        Message::Transfer(TransferMessage::QrAddressListRequested),
                    );
                    lines.push(code.key("二维码"));
                }
                lines.push(Note::Hint(self.status.clone()).view().key("状态"));
                let progress = self.progress.clone().map(|words| Note::Hint(words).view());
                lines.extend(progress.map(|progress| progress.key("进度")));
            }
        }
        container(gathering(lines).gap(10.0))
            .padding(14.0)
            .background(Tone::Raised)
            .corner(tondo_ui::Corner::Panel)
            .width(tondo_ui::fill())
            .into()
    }
}

/// 「notes.txt」或「notes.txt 等 3 项」：文件名是用户内容，不做本地化。
fn sending_summary(paths: &[PathBuf]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    let name = first
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| first.to_string_lossy().into_owned());
    let name = format_middle_ellipsized_text(&name, NAME_MAX_CHARS);
    match paths.len() - 1 {
        0 => name,
        more => tr!("%1 and %2 more", name, more),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_the_first_file_and_counts_the_rest() {
        assert_eq!(
            sending_summary(&[PathBuf::from("/home/a/notes.txt")]),
            "notes.txt"
        );
        assert_eq!(
            sending_summary(&[
                PathBuf::from("/home/a/notes.txt"),
                PathBuf::from("/home/a/b.png"),
                PathBuf::from("/home/a/c"),
            ]),
            tr!("%1 and %2 more", "notes.txt", 2)
        );
    }
}
