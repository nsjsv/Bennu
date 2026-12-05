//! 侧栏行的共同样子：几何、图标加名字的一行、带状态的设备行、分组标题。主程序侧栏与文件选择器侧栏
//! 用这一份，两边看起来一样。

use bennu_localization::tr;
use iced::alignment::Vertical;
use iced::widget::tooltip::Position as TooltipPosition;
use iced::widget::{container, row, text, Row};
use iced::{Alignment, Element, Length};

use crate::controls::{full_name_bubble, spinner, tooltip};
use crate::icons::{themed_icon, IconSymbol, IconTone};
use crate::measured_text::{
    measured_middle_ellipsized_text, measured_middle_ellipsized_text_with_hint,
};
use crate::styles::muted_text_color;
use crate::typography::{BODY_SIZE, BOLD, CAPTION_SIZE};

pub const SIDEBAR_ICON_SIZE: f32 = 16.0;
pub const SIDEBAR_RESIZE_HANDLE_WIDTH: f32 = 6.0;
pub const SIDEBAR_ROW_PADDING_X: f32 = 8.0;
pub const SIDEBAR_LABEL_SPACING: f32 = 8.0;
/// 行高固定，不跟字号变：拖动收藏调顺序时动画按行高加间距一格一格地挪。
pub const SIDEBAR_ROW_HEIGHT: f32 = 32.0;
pub const SIDEBAR_ROW_SPACING: f32 = 2.0;
pub const SIDEBAR_SECTION_LABEL_HEIGHT: f32 = 30.0;
pub const SIDEBAR_LIST_PADDING_TOP: f32 = 4.0;
pub const SIDEBAR_LIST_PADDING_X: f32 = 8.0;
pub const SIDEBAR_LIST_PADDING_BOTTOM: f32 = 12.0;

/// 一行放不下的名字：中间省略，鼠标停一会儿显示全文。
pub fn ellipsized_with_full_text<'a, Message: 'a>(
    content: String,
    size: f32,
) -> Element<'a, Message> {
    measured_middle_ellipsized_text_with_hint(content.clone(), size, full_name_bubble(content))
}

/// 图标 + 名字。
pub fn sidebar_label<'a, Message: 'a>(
    icon: IconSymbol,
    label: &str,
    tone: IconTone,
) -> Row<'a, Message> {
    sidebar_icon_label(Element::from(themed_icon(icon, tone, SIDEBAR_ICON_SIZE)), label)
}

/// 图标是调用方画好的（收藏夹的彩色文件夹、设了样式的文件夹），边长 `SIDEBAR_ICON_SIZE`。
pub fn sidebar_icon_label<'a, Message: 'a>(
    icon: Element<'a, Message>,
    label: &str,
) -> Row<'a, Message> {
    row![icon, ellipsized_with_full_text(label.to_owned(), BODY_SIZE)]
        .spacing(SIDEBAR_LABEL_SPACING)
        .align_y(Alignment::Center)
}

/// 设备、网络位置：和位置行一样一行名字。没挂载、没连接的整行变灰，正在挂载、连接、解锁时图标换成转圈；
/// 挂载点、大小、状态放在悬停提示里。
pub fn sidebar_status_label<'a, Message: 'a>(
    icon: IconSymbol,
    label: String,
    status: String,
    available: bool,
    pending: bool,
    tone: IconTone,
) -> Element<'a, Message> {
    let status = if pending { tr!("Working...") } else { status };
    let icon: Element<'a, Message> = if pending {
        spinner(SIDEBAR_ICON_SIZE)
    } else if available {
        themed_icon(icon, tone, SIDEBAR_ICON_SIZE).into()
    } else {
        themed_icon(icon, IconTone::Muted, SIDEBAR_ICON_SIZE).into()
    };
    let mut name = container(measured_middle_ellipsized_text(label.clone(), BODY_SIZE));
    if !available {
        name = name.style(|theme| container::Style {
            text_color: Some(muted_text_color(theme)),
            ..container::Style::default()
        });
    }
    tooltip(
        row![icon, name]
            .spacing(SIDEBAR_LABEL_SPACING)
            .align_y(Alignment::Center),
        full_name_bubble(format!("{label}\n{status}")),
        TooltipPosition::Bottom,
    )
}

/// 分组标题（收藏夹、网络、设备）：小号粗体灰字，固定高度。
pub fn sidebar_section_label<'a, Message: 'a>(label: String) -> Element<'a, Message> {
    container(sidebar_section_title(label))
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_SECTION_LABEL_HEIGHT))
        .align_y(Vertical::Bottom)
        .width(Length::Fill)
        .into()
}

/// 分组标题的字（旁边还要放按钮的分组自己排外框）。
pub fn sidebar_section_title<'a, Message: 'a>(label: String) -> Element<'a, Message> {
    let needs_advanced_shaping = !label.is_ascii();
    let mut title = text(label)
        .size(CAPTION_SIZE)
        .font(BOLD)
        .style(|theme: &iced::Theme| iced::widget::text::Style {
            color: Some(muted_text_color(theme)),
        });
    if needs_advanced_shaping {
        title = title.shaping(iced::widget::text::Shaping::Advanced);
    }
    title.into()
}
