use iced::widget::{button, container, row, scrollable, Button, Column};
use iced::{Alignment, Element, Length, Padding};

use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::appearance::{enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction};
use crate::model::{Message, ScrollbarRegion};
use bennu_preview::panel_text::readable_text;
use bennu_theme::icons::IconSymbol;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::styles::sidebar_item_button_style;

use super::{themed_icon, IconTone, MENU_ICON_SIZE};
use bennu_theme::sidebar_rows::{
    SIDEBAR_LABEL_SPACING, SIDEBAR_LIST_PADDING_BOTTOM, SIDEBAR_LIST_PADDING_TOP,
    SIDEBAR_LIST_PADDING_X, SIDEBAR_ROW_HEIGHT, SIDEBAR_ROW_PADDING_X, SIDEBAR_ROW_SPACING,
};

/// 设置窗口的侧栏宽度，与主窗口侧栏的默认宽度一致（主窗口侧栏可拖宽，另算）。
pub(super) const AUXILIARY_SIDEBAR_WIDTH: f32 = bennu_sidebar::DEFAULT_SIDEBAR_WIDTH;

/// 侧栏顶栏下面的分类列表；行的几何取主窗口侧栏的常量，两处侧栏看起来是同一个东西。
pub(super) fn auxiliary_sidebar_list<'a>(items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    Column::with_children(items)
        .spacing(SIDEBAR_ROW_SPACING)
        .padding(Padding {
            top: SIDEBAR_LIST_PADDING_TOP,
            right: SIDEBAR_LIST_PADDING_X,
            bottom: SIDEBAR_LIST_PADDING_BOTTOM,
            left: SIDEBAR_LIST_PADDING_X,
        })
        .width(Length::Fill)
        .into()
}

pub(super) fn auxiliary_sidebar_button(
    icon: IconSymbol,
    label: String,
    selected: bool,
    message: Message,
) -> Button<'static, Message> {
    let tone = if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    let content = row![
        themed_icon(icon, tone, MENU_ICON_SIZE),
        readable_text(label)
    ]
    .spacing(SIDEBAR_LABEL_SPACING)
    .align_y(Alignment::Center);
    button(container(content).center_y(Length::Fill))
        .on_press(message)
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .width(Length::Fill)
        .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
        .style(move |theme, status| sidebar_item_button_style(theme, status, selected))
}

pub(super) fn auxiliary_detail_scroller<'a>(
    content: Column<'a, Message>,
    scroll_region: ScrollbarRegion,
) -> Element<'a, Message> {
    let content = container(content).padding(18).width(Length::Fill);
    let smooth = smooth_scroll(&scroll_region);
    let scroller = scrollable(smooth.capture(content))
        .id(smooth_scroll_id(&scroll_region))
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style);
    let scroller = smooth.drive(enhanced_scrollbar(scroller, ScrollbarAxis::Vertical));

    container(scroller)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
