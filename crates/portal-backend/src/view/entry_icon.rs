//! 条目的图标槽（列表、大图、多栏共用，与主程序同一套规则）：有缩略图（图片、视频、文件夹封面）
//! 就放缩略图占满槽；坏链接放警告图标；设了颜色、小图标的文件夹放上色的文件夹；其余放类型图标
//! （按主程序设置，彩色图标不随选中染色，单色图标跟着选中换色）。画的是链接指向的东西时右下角加
//! 链接角标。

use bennu_preview::entry_icons::{file_entry_icon, link_badge};
use bennu_preview::folder_looks::entry_icon_with_style;
use bennu_theme::entry_badges::with_entry_badges;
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
        let thumbnail = image(cached.image_handle())
            .width(Length::Fixed(slot))
            .height(Length::Fixed(slot))
            .opacity(opacity)
            .into();
        return with_entry_badges(thumbnail, slot, link_badge(entry));
    }
    let icon: Element<'static, SessionMessage> = if entry.is_broken_symlink() {
        themed_icon(IconSymbol::TriangleAlert, IconTone::Warning, icon_size)
            .opacity(opacity)
            .into()
    } else {
        let icon = file_entry_icon(look.style, entry);
        let icon = if look.open { icon.opened() } else { icon };
        entry_icon_with_style(
            icon,
            entry.folder_style().filter(|style| !style.is_default()),
            icon_tone_style(look.tone),
            icon_size,
            opacity,
        )
    };
    container(with_entry_badges(icon, icon_size, link_badge(entry)))
        .center_x(Length::Fixed(slot))
        .center_y(Length::Fixed(slot))
        .into()
}
