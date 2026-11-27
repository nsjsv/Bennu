//! 目标盘放不下的框：往哪儿写、要多少、剩多少；「取消」「重试」。

use iced::Element;

use super::dialog::{self, Dialog};
use crate::app::space_shortage::{SpaceShortageAnswer, SpaceShortagePrompt};
use crate::formatting::format_file_size;
use crate::model::Message;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{normal_button, suggested_button};

pub(super) fn space_shortage_panel(prompt: &SpaceShortagePrompt) -> Element<'_, Message> {
    let shortage = &prompt.shortage;
    let body = dialog::fields(vec![
        dialog::hint(tr!(
            "%1 needs %2, but only %3 is free there.",
            shortage.destination.to_string_lossy(),
            format_file_size(shortage.required_bytes),
            format_file_size(shortage.available_bytes)
        )),
        dialog::hint(tr!(
            "Nothing has been written yet. Make some room, then press Retry."
        )),
    ]);
    Dialog::new(tr!("Not Enough Space"), body)
        .actions(vec![
            normal_button(readable_text(tr!("Cancel")))
                .on_press(Message::SpaceShortageAnswered(SpaceShortageAnswer::Cancel))
                .into(),
            suggested_button(readable_text(tr!("Retry")))
                .on_press(Message::SpaceShortageAnswered(SpaceShortageAnswer::Retry))
                .into(),
        ])
        .into()
}
