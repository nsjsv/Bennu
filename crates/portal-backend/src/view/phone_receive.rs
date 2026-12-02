//! 「从手机接收」的面板：开着时占住文件区。等扫码时一个二维码（电脑有几个局域网地址时能换一条），
//! 手机在发时收到多少，出错、超时写原因。收完面板自己收起，列表落到收到的文件上。

use bennu_localization::tr;
use bennu_preview::formatting::format_file_size;
use bennu_theme::controls::normal_button;
use bennu_theme::typography::CAPTION_SIZE;
use iced::widget::{column, container, image, row};
use iced::{alignment, Element, Length};

use super::{centered_muted_text, readable_label};
use crate::picker_session::phone_receive::{PhoneReceive, PhoneReceiveMessage};
use crate::picker_session::{PickerSession, SessionMessage};

/// 二维码显示多大（与主程序的同）。
const QR_DISPLAY_SIZE: f32 = 220.0;

pub(super) fn phone_receive_panel(
    session: &PickerSession,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Option<Element<'static, SessionMessage>> {
    let phase = session.phone_receive()?;
    let send = move |message| emit(SessionMessage::PhoneReceive(message));
    let close =
        normal_button(readable_label(tr!("Close"))).on_press(send(PhoneReceiveMessage::Closed));
    let mut content = column![]
        .spacing(12)
        .align_x(alignment::Horizontal::Center)
        .max_width(420);
    content = match phase {
        PhoneReceive::Starting => content
            .push(centered_muted_text(tr!("Getting ready...")))
            .push(close),
        PhoneReceive::Waiting {
            urls,
            shown,
            qr,
            local_send_name,
        } => {
            let mut buttons = row![].spacing(8);
            if urls.len() > 1 {
                buttons = buttons.push(
                    normal_button(readable_label(tr!("Try another address")))
                        .on_press(send(PhoneReceiveMessage::AddressSwitched)),
                );
            }
            content = content
                .push(readable_label(tr!(
                    "Scan with the phone, then pick the files to send on the page that opens"
                )))
                .push(
                    image(qr.clone())
                        .filter_method(image::FilterMethod::Nearest)
                        .width(Length::Fixed(QR_DISPLAY_SIZE))
                        .height(Length::Fixed(QR_DISPLAY_SIZE)),
                )
                .push(readable_label(urls[*shown].clone()).size(CAPTION_SIZE))
                .push(centered_muted_text(tr!(
                    "The phone has to be on the same network as this computer"
                )));
            if let Some(name) = local_send_name {
                content = content.push(centered_muted_text(tr!(
                    "Sending with the LocalSend app to “%1” works too",
                    name
                )));
            }
            content.push(buttons.push(close))
        }
        PhoneReceive::Receiving { .. } => {
            let (received, total) = phase.progress().unwrap_or_default();
            content
                .push(readable_label(tr!(
                    "Receiving from the phone: %1 of %2",
                    format_file_size(received),
                    format_file_size(total)
                )))
                .push(close)
        }
        PhoneReceive::Failed(reason) => content
            .push(centered_muted_text(tr!(
                "Could not start receiving: %1",
                reason
            )))
            .push(close),
        PhoneReceive::TimedOut => content
            .push(centered_muted_text(tr!(
                "No phone sent anything for 10 minutes, so receiving stopped"
            )))
            .push(
                row![
                    normal_button(readable_label(tr!("Start Again")))
                        .on_press(send(PhoneReceiveMessage::Requested)),
                    close,
                ]
                .spacing(8),
            ),
    };
    Some(container(content).center(Length::Fill).into())
}
