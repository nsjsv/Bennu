use iced::widget::{container, scrollable, Column};
use iced::{Element, Length};

use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::appearance::{enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction};
use crate::model::{Message, ScrollbarRegion};
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};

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
