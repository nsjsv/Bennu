//! 「从手机接收」的面板：开着时占住文件区。等扫码时一个二维码（电脑有几个局域网地址时能换一条），手机在发时收到
//! 多少，出错、超时写原因。收完面板自己收起，列表落到收到的文件上。规则在会话里。

use bennu_localization::tr;
use bennu_preview::formatting::format_file_size;
use bennu_ui_types::window;
use tondo_ui::{
    button, column, container, fill, image, paragraph, row, swap, text, Align, Element, TextSize,
    Tone,
};

use super::PortalShell;
use crate::picker_session::phone_receive::{PhoneReceive, PhoneReceiveMessage};
use crate::picker_session::{PickerSession, SessionMessage};

const MAX_WIDTH: f32 = 420.0;
/// 二维码至少画这么大（和主程序的一样）；生成的图小于它时按整数倍放大，格子边还是齐的。
const QR_DISPLAY_SIZE: f32 = 220.0;

pub(super) fn panel(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Option<Element<PortalShell>> {
    let phase = session.phone_receive()?;
    let send = move |message: PhoneReceiveMessage| {
        move |shell: &mut PortalShell| {
            shell.session_message(portal, SessionMessage::PhoneReceive(message.clone()));
        }
    };
    let close = || button(tr!("Close")).on_press(send(PhoneReceiveMessage::Closed));
    // 说明可能比面板宽：折行，居中。
    let line = |words: String| -> Element<PortalShell> {
        paragraph(words).align(Align::Center).width(fill()).into()
    };
    let muted = |words: String| -> Element<PortalShell> {
        paragraph(words)
            .tone(Tone::Muted)
            .align(Align::Center)
            .width(fill())
            .into()
    };
    let parts: Vec<Element<PortalShell>> = match phase {
        PhoneReceive::Starting => vec![muted(tr!("Getting ready...")), close().into()],
        PhoneReceive::Waiting {
            urls,
            shown,
            qr,
            local_send_name,
        } => {
            let mut parts = vec![line(tr!(
                "Scan with the phone, then pick the files to send on the page that opens"
            ))];
            if let Some(picture) = shell.preview_picture(qr) {
                let own = picture.width() as f32;
                let edge = own * (QR_DISPLAY_SIZE / own).ceil();
                parts.push(image(picture).width(edge).height(edge).into());
            }
            parts.push(text(urls[*shown].clone()).size(TextSize::Caption).into());
            parts.push(muted(tr!(
                "The phone has to be on the same network as this computer"
            )));
            if let Some(name) = local_send_name {
                parts.push(muted(tr!(
                    "Sending with the LocalSend app to “%1” works too",
                    name
                )));
            }
            let mut buttons: Vec<Element<PortalShell>> = Vec::new();
            if urls.len() > 1 {
                buttons.push(
                    button(tr!("Try another address"))
                        .on_press(send(PhoneReceiveMessage::AddressSwitched))
                        .into(),
                );
            }
            buttons.push(close().into());
            parts.push(row(buttons).gap(8.0).into());
            parts
        }
        PhoneReceive::Receiving { .. } => {
            let (received, total) = phase.progress().expect("在收的时候有进度");
            vec![
                line(tr!(
                    "Receiving from the phone: %1 of %2",
                    format_file_size(received),
                    format_file_size(total)
                )),
                close().into(),
            ]
        }
        PhoneReceive::Failed(reason) => vec![
            muted(tr!("Could not start receiving: %1", reason)),
            close().into(),
        ],
        PhoneReceive::TimedOut => vec![
            muted(tr!(
                "No phone sent anything for 10 minutes, so receiving stopped"
            )),
            row![
                button(tr!("Start Again")).on_press(send(PhoneReceiveMessage::Requested)),
                close(),
            ]
            .gap(8.0)
            .into(),
        ],
    };
    let words = column(parts)
        .gap(12.0)
        .align(Align::Center)
        .width(MAX_WIDTH);
    let page = container(words).center().width(fill()).height(fill());
    let page = Element::from(page).key(std::mem::discriminant(phase));
    Some(swap(page).fading_in().into())
}
