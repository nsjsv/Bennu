//! 扫码下载和从手机接收共用的「选地址、出码」：先列本机地址，点一个才出码，下面是链接和「重新选择地址」。

use tondo_ui::{button, column, container, gathering, paragraph, text, Align, TextSize, Tone};

use super::app::WindowsApp;
use super::page::Item;
use crate::app::transfer::QrLinks;
use crate::model::Message;

/// 二维码画多大（逻辑像素）。
const QR_SIZE: f32 = 220.0;

/// `caption` 是码下面那句话（带链接），`choose` 是选了第几个地址，`addresses` 是回到地址列表。
pub(super) fn qr_view(
    app: &WindowsApp,
    links: &QrLinks,
    caption: fn(&str) -> String,
    choose: fn(usize) -> Message,
    addresses: Message,
) -> Item {
    let chosen = links.chosen.and_then(|index| links.urls.get(index));
    let shown: Item = match chosen {
        Some(url) => column![
            container(app.qr_code(url, QR_SIZE))
                .align_x(Align::Center)
                .width(tondo_ui::fill()),
            paragraph(caption(url))
                .size(TextSize::Caption)
                .tone(Tone::Muted),
            button(tr!("Choose another address"))
                .on_press(move |app: &mut WindowsApp| app.send(addresses.clone())),
        ]
        .gap(10.0)
        .width(tondo_ui::fill())
        .into(),
        None => {
            let mut lines: Vec<Item> = vec![text(tr!("Choose an address your phone can reach"))
                .align(Align::Center)
                .width(tondo_ui::fill())
                .into()];
            lines.extend(links.urls.iter().enumerate().map(|(index, url)| {
                button(display_address(url).to_owned())
                    .on_press(move |app: &mut WindowsApp| app.send(choose(index)))
                    .width(tondo_ui::fill())
                    .into()
            }));
            column(lines).gap(8.0).width(tondo_ui::fill()).into()
        }
    };
    // 选了地址换成码、退回去选别的：一个收起一个展开。
    gathering(vec![shown.key(chosen.is_some())]).into()
}

/// 地址列表只显示 host:port，不展示带随机码的完整链接。
fn display_address(url: &str) -> &str {
    url.strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_list_hides_the_secret_part_of_the_link() {
        assert_eq!(
            display_address("http://192.168.1.5:49152/abcdef"),
            "192.168.1.5:49152"
        );
    }
}
