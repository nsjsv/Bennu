//! 进不去的文件夹、以管理员身份看的文件夹：文件区里的说明、问要不要以管理员身份打开的框、提醒条。

use std::path::Path;

use iced::widget::{button, container, row, Column};
use iced::{Alignment, Element, Length};

use crate::app::admin_folders::AdminFolderMessage;
use crate::appearance::transparent_button_style;
use crate::model::{Message, ReadFailureReason};
use bennu_preview::panel_text::readable_text;
use bennu_theme::icons::IconSymbol;
use bennu_theme::typography::CAPTION_SIZE;

use super::network_neighborhood::centered_muted_text;
use super::trash_warning::notice_bar_style;
use super::{themed_icon, IconTone, MENU_ICON_SIZE};

/// 读不出来时文件区只有一两行字；要以管理员身份打开，问的框浮在窗口上
/// （[`admin_open_prompt_panel`]）。
pub(super) fn read_failure_view<'a>(reason: &ReadFailureReason) -> Element<'a, Message> {
    container(
        Column::with_children(
            crate::app::asks::read_failure_lines(reason)
                .into_iter()
                .map(centered_muted_text),
        )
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
