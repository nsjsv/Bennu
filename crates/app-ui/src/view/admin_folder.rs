//! 进不去的文件夹、以管理员身份看的文件夹：文件区里的说明和提醒条。

use std::path::Path;

use iced::widget::{button, container, row, Column};
use iced::{Alignment, Element, Length};

use crate::app::admin_folders::AdminFolderMessage;
use crate::appearance::transparent_button_style;
use crate::model::{BrowserLocation, Message, ReadFailureReason};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::normal_button;
use bennu_theme::icons::IconSymbol;
use bennu_theme::typography::CAPTION_SIZE;

use super::local_send_tiles::centered_muted_text;
use super::trash_warning::notice_bar_style;
use super::{themed_icon, IconTone, MENU_ICON_SIZE};

/// 读不出来时文件区只有这些：为什么，和「以管理员身份打开」。
pub(super) fn read_failure_view<'a>(
    location: &BrowserLocation,
    reason: &ReadFailureReason,
) -> Element<'a, Message> {
    let mut lines = match reason {
        ReadFailureReason::PermissionDenied => {
            vec![centered_muted_text(tr!(
                "No permission to view this folder"
            ))]
        }
        ReadFailureReason::NotAuthorized => vec![
            centered_muted_text(tr!("Administrator access was not granted.")),
            centered_muted_text(tr!(
                "The password prompt comes from your desktop's polkit agent."
            )),
        ],
        ReadFailureReason::AdministratorFailed(reason) => vec![centered_muted_text(tr!(
            "Could not open as administrator: %1",
            reason
        ))],
    };
    let directory = location
        .directory()
        .or_else(|| location.administrator_directory());
    if let Some(directory) = directory {
        lines.push(
            normal_button(readable_text(tr!("Open as Administrator")))
                .on_press(open_as_administrator(directory))
                .into(),
        );
    }
    container(
        Column::with_children(lines)
            .spacing(12)
            .align_x(Alignment::Center)
            .max_width(420),
    )
    .center(Length::Fill)
    .into()
}

/// 以管理员身份看着时顶上的提醒：这里的改动直接作用到系统；可以换回普通身份。
pub(super) fn administrator_notice<'a>(directory: &Path) -> Element<'a, Message> {
    let content = row![
        themed_icon(IconSymbol::Lock, IconTone::Warning, MENU_ICON_SIZE),
        readable_text(tr!(
            "Browsing as administrator. Changes here affect the system."
        ))
        .width(Length::Fill),
        button(readable_text(tr!("Open Normally")).size(CAPTION_SIZE))
            .padding([4, 6])
            .style(transparent_button_style())
            .on_press(Message::AdminFolder(AdminFolderMessage::Left(
                directory.to_path_buf()
            ))),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);
    container(container(content).padding(10).style(notice_bar_style))
        .padding([8, 18])
        .width(Length::Fill)
        .into()
}

fn open_as_administrator(directory: &Path) -> Message {
    Message::AdminFolder(AdminFolderMessage::Opened(directory.to_path_buf()))
}
