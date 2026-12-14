//! 改了要重启才生效的设置（显卡、字体）以后，主窗口里提示重启。

use iced::{Element, Length};

use super::dialog::Dialog;
use crate::model::Message;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{normal_button, suggested_button};

const RENDERER_RESTART_NOTICE_WIDTH: f32 = 420.0;

pub(super) fn restart_notice_panel() -> Element<'static, Message> {
    Dialog::new(
        tr!("Restart Required"),
        readable_text(tr!("This change takes effect after restarting Bennu.")).width(Length::Fill),
    )
    .actions(vec![
        normal_button(readable_text(tr!("OK")))
            .on_press(Message::RestartNoticeDismissed)
            .into(),
        suggested_button(readable_text(tr!("Restart")))
            .on_press(Message::RestartRequested)
            .into(),
    ])
    .width(RENDERER_RESTART_NOTICE_WIDTH)
    .into()
}
