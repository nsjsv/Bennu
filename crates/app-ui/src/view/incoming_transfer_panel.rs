//! 接收确认 Modal：不是收藏的设备发来文件时弹出（主窗口同层）。

use std::ffi::OsStr;

use iced::widget::{column, container, row, scrollable};
use iced::{Alignment, Element, Length};

use crate::app::transfer::{
    incoming_entries, IncomingEntry, IncomingTransferConfirmation, TransferMessage,
};
use crate::model::Message;
use bennu_localization::format_file_size;
use bennu_preview::entry_icons::{named_entry_icon, EntryIcon};
use bennu_preview::panel_text::readable_text;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use file_core::FileKind;

use super::dialog::{self, Dialog};
use super::{icon_tone_style, IconTone, MENU_ICON_SIZE};
use bennu_theme::controls::check_box;
use bennu_theme::controls::{normal_button, suggested_button};
use bennu_theme::typography::CAPTION_SIZE;

/// 接收确认 Modal：设备名 + 文件清单 + 加入收藏 + 接受/拒绝（R7）。
pub(super) fn incoming_transfer_confirmation_panel(
    incoming: &IncomingTransferConfirmation,
    icons: FileIconStyle,
) -> Element<'_, Message> {
    let summary = tr!(
        "%1 wants to send %2 item(s)",
        incoming.device.alias,
        incoming.files.len()
    );
    let mut file_list = column![].spacing(4).width(Length::Fill);
    for entry in incoming_entries(&incoming.files) {
        let (icon, name, size) = match entry {
            IncomingEntry::Folder { name, files, bytes } => (
                incoming_entry_icon(icons, FileKind::Directory, &name),
                name,
                tr!("%1 file(s) · %2", files, format_file_size(bytes)),
            ),
            IncomingEntry::File { name, bytes } => (
                incoming_entry_icon(icons, FileKind::File, &name),
                name,
                format_file_size(bytes),
            ),
        };
        file_list = file_list.push(
            row![
                icon.view(MENU_ICON_SIZE, icon_tone_style(IconTone::Normal), 1.0),
                readable_text(name).width(Length::Fill),
                readable_text(size).size(CAPTION_SIZE),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }
    // 明文设备的身份是自报的，收藏不了。
    let add_to_favorites = incoming.device.is_certified().then(|| {
        check_box(incoming.add_to_favorites)
            .label(tr!("Add to favorites"))
            .on_toggle(|add| Message::Transfer(TransferMessage::IncomingAddToFavoritesToggled(add)))
    });
    let actions = vec![
        normal_button(readable_text(tr!("Decline")))
            .on_press(Message::Transfer(TransferMessage::IncomingConfirmed {
                accept: false,
            }))
            .into(),
        suggested_button(readable_text(tr!("Accept")))
            .on_press(Message::Transfer(TransferMessage::IncomingConfirmed {
                accept: true,
            }))
            .into(),
    ];
    let mut body = dialog::fields(vec![container(scrollable(file_list))
        .height(Length::Fixed(132.0))
        .width(Length::Fill)
        .into()]);
    if let Some(add_to_favorites) = add_to_favorites {
        body = body.push(add_to_favorites);
    }
    Dialog::new(tr!("Incoming files"), body)
        .subtitle(summary)
        .actions(actions)
        .into()
}

/// 彩色图标按名字挑；单色时和原来一样，只分文件夹和文件。
pub(crate) fn incoming_entry_icon(icons: FileIconStyle, kind: FileKind, name: &str) -> EntryIcon {
    match icons {
        FileIconStyle::Colored => named_entry_icon(icons, kind, OsStr::new(name)),
        FileIconStyle::Monochrome => EntryIcon::Monochrome(match kind {
            FileKind::Directory => IconSymbol::Folder,
            _ => IconSymbol::File,
        }),
    }
}
