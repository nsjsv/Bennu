//! 条目的图标槽（列表、大图、多栏共用，与主程序同一套规则）：有缩略图（图片、视频、文件夹封面）
//! 就放缩略图占满槽；坏链接放警告图标；设了颜色、小图标的文件夹放上色的文件夹；其余放类型图标。

use bennu_preview::entry_icons::file_entry_icon_symbol;
use bennu_preview::folder_looks::styled_folder_icon;
use bennu_theme::icons::{icon_tone_style, themed_icon, IconSymbol, IconTone};
use file_core::entry::DirectoryEntry;
use iced::widget::{container, image};
use iced::{Element, Length};

use crate::picker_session::{PickerSession, SessionMessage};

/// `slot`：槽（也是缩略图）的边长；`icon_size`：图标在槽里画多大。
pub(super) fn entry_icon(
    session: &PickerSession,
    entry: &DirectoryEntry,
    tone: IconTone,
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
        styled_folder_icon(style, icon_tone_style(tone), icon_size, opacity)
    } else {
        themed_icon(file_entry_icon_symbol(entry), tone, icon_size)
            .opacity(opacity)
            .into()
    };
    container(icon)
        .center_x(Length::Fixed(slot))
        .center_y(Length::Fixed(slot))
        .into()
}
