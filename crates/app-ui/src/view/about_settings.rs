//! 设置「关于」分类页：应用标识（图标 + 名称 + 版本）、许可证说明、开源仓库链接、日志入口和复制诊断信息。

use crate::app::FileBrowser;
use crate::appearance::muted_text_color;
use crate::model::{Message, SettingsSubpage};
use bennu_preview::panel_text::readable_text;
use iced::widget::{column, container, image, text};
use iced::{Alignment, Background, Border, Color, Element, Length, Theme};

use super::settings_group::{
    copy_row, link_row, navigation_row, notice_row, settings_card, settings_group, RowNote,
};
use bennu_theme::typography::{BOLD, CAPTION_SIZE, TITLE_SIZE};

/// 品牌展示名，不做翻译。
const APP_DISPLAY_NAME: &str = "Bennu";

/// 关于分类页：图标名称版本在卡片外，下面许可证、仓库链接、日志和诊断信息。
pub(super) fn about_settings_sections(browser: &FileBrowser) -> Vec<Element<'static, Message>> {
    let troubleshooting_note = if browser.troubleshooting_info_copied {
        tr!("Copied. Paste it into your bug report.")
    } else {
        tr!("Version, system and how the window is drawn, for bug reports. No file names or paths.")
    };
    vec![
        app_identity_row(),
        settings_group(
            tr!("License"),
            None,
            vec![
                notice_row(RowNote::Hint(tr!(
                    "Bennu is free software released under the GNU General Public License, version 3 or later."
                ))),
                // 内置图标的许可证随安装包装在 /usr/share/licenses/bennu/ 下。
                notice_row(RowNote::Hint(tr!(
                    "File and folder icons come from Material Icon Theme (MIT License). Interface icons and the monochrome file icons come from Lucide (ISC License)."
                ))),
            ],
        ),
        settings_card(vec![
            link_row(
                tr!("GitHub repository"),
                Some(RowNote::Hint(tr!(
                    "Report issues or browse the source code in your browser."
                ))),
                Message::AboutRepositoryLinkPressed,
            ),
            navigation_row(
                tr!("Logs"),
                None,
                Message::SettingsSubpageOpened(SettingsSubpage::Logs),
            ),
            copy_row(
                tr!("Copy Troubleshooting Info"),
                Some(RowNote::Hint(troubleshooting_note)),
                Message::TroubleshootingInfoCopyRequested,
            ),
        ]),
    ]
}

fn app_identity_row() -> Element<'static, Message> {
    let icon_size = crate::app_icon::DISPLAY_ICON_SIZE;
    let version = tr!("Version %1", env!("CARGO_PKG_VERSION"));
    // 草图复刻：图标、名称、版本竖排居中。图标位图四角透明，用同色白底
    // 容器垫平（底色取自 512 源的贴片底色），圆角比例与源图一致。
    column![
        container(
            image::Image::new(crate::app_icon::display_icon_handle())
                .width(Length::Fixed(icon_size))
                .height(Length::Fixed(icon_size))
        )
        .width(Length::Fixed(icon_size))
        .height(Length::Fixed(icon_size))
        .style(move |_theme| iced::widget::container::Style {
            background: Some(Background::Color(Color::WHITE)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: iced::border::radius(icon_size * 0.22),
            },
            ..iced::widget::container::Style::default()
        }),
        readable_text(APP_DISPLAY_NAME.to_owned())
            .size(TITLE_SIZE)
            .font(BOLD),
        text(version)
            .size(CAPTION_SIZE)
            .style(|theme: &Theme| iced::widget::text::Style {
                color: Some(muted_text_color(theme)),
            }),
    ]
    .spacing(6)
    .align_x(Alignment::Center)
    .width(Length::Fill)
    .into()
}
