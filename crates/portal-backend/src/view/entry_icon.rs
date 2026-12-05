//! 条目的图标槽（列表、大图、多栏共用，与主程序同一套规则）：有缩略图（图片、视频、文件夹封面）
//! 就放缩略图占满槽；坏链接放警告图标；设了颜色、小图标的文件夹放上色的文件夹；其余放类型图标
//! （按主程序设置，彩色图标不随选中染色，单色图标跟着选中换色）。

use bennu_preview::entry_icons::file_entry_icon;
use bennu_preview::folder_looks::{styled_entry_folder_icon, styled_folder_icon};
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::{icon_tone_style, themed_icon, IconSymbol, IconTone};
use file_core::entry::DirectoryEntry;
use iced::widget::{container, image};
use iced::{Element, Length};

use crate::picker_session::{PickerSession, SessionMessage};

/// 图标画成什么样：主程序设置里选的图标风格；单色图标的颜色（选中行上换色）；文件夹画不画成
/// 打开的（多栏里展开着的、列表里展开了的）。
#[derive(Debug, Clone, Copy)]
pub(super) struct IconLook {
    pub(super) style: FileIconStyle,
    pub(super) tone: IconTone,
    pub(super) open: bool,
}

/// `slot`：槽（也是缩略图）的边长；`icon_size`：图标在槽里画多大。
pub(super) fn entry_icon(
    session: &PickerSession,
    entry: &DirectoryEntry,
    look: IconLook,
    opacity: f32,
    slot: f32,
    icon_size: f32,
) -> Element<'static, SessionMessage> {
    if let Some(cached) = session.entry_thumbnail(entry) {
        return image(cached.image_handle())
            .width(Length::Fixed(slot))
            .height(Length::Fixed(slot))
            .opacity(opacity)
            .into();
    }
    let icon: Element<'static, SessionMessage> = if entry.is_broken_symlink() {
        themed_icon(IconSymbol::TriangleAlert, IconTone::Warning, icon_size)
            .opacity(opacity)
            .into()
    } else if let Some(style) = entry.folder_style().filter(|style| !style.is_default()) {
        match look.style {
            FileIconStyle::Colored => {
                styled_entry_folder_icon(style, look.open, icon_size, opacity)
            }
            FileIconStyle::Monochrome => {
                styled_folder_icon(style, icon_tone_style(look.tone), icon_size, opacity)
            }
        }
    } else {
        let icon = file_entry_icon(look.style, entry);
        let icon = if look.open { icon.opened() } else { icon };
        icon.view(icon_size, icon_tone_style(look.tone), opacity)
    };
    container(icon)
        .center_x(Length::Fixed(slot))
        .center_y(Length::Fixed(slot))
        .into()
}
