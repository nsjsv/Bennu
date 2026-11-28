//! 侧栏的「标签」一组：搜索服务索引到的全部标签，彩色圆点加名字；点开是带这个标签的文件和
//! 文件夹，右键选颜色。一个都没有（或服务没运行）时不显示这一组。

use iced::alignment::Vertical;
use iced::widget::{button, container, mouse_area, row, Column};
use iced::{Alignment, Element, Length};

use super::{
    ellipsized_with_full_text, sidebar_row_button_style, sidebar_section_label,
    SIDEBAR_LABEL_SPACING,
};
use super::{SIDEBAR_ROW_HEIGHT, SIDEBAR_ROW_PADDING_X, SIDEBAR_ROW_SPACING};
use crate::app::tags::TagMessage;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::tags::tag_dot;
use crate::view::MENU_ICON_SIZE;
use bennu_theme::typography::BODY_SIZE;

pub(super) fn tags_section(browser: &FileBrowser) -> Option<Element<'_, Message>> {
    if browser.known_tags.is_empty() {
        return None;
    }
    let colors = &browser.user_config().tag_colors;
    let mut section = Column::new()
        .spacing(SIDEBAR_ROW_SPACING)
        .push(sidebar_section_label(tr!("Tags")));
    for tag in &browser.known_tags {
        let label = row![
            container(tag_dot(colors.color_of(tag)))
                .width(Length::Fixed(MENU_ICON_SIZE))
                .center_x(Length::Fixed(MENU_ICON_SIZE)),
            ellipsized_with_full_text(tag.as_str().to_owned(), BODY_SIZE),
        ]
        .spacing(SIDEBAR_LABEL_SPACING)
        .align_y(Alignment::Center);
        let item = button(
            container(label)
                .height(Length::Fill)
                .align_y(Vertical::Center),
        )
        .on_press(Message::Tags(TagMessage::SidebarTagOpened(tag.clone())))
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
        .width(Length::Fill)
        .style(sidebar_row_button_style(false));
        section = section.push(mouse_area(item).on_right_press(Message::Tags(
            TagMessage::SidebarTagMenuRequested(tag.clone()),
        )));
    }
    Some(section.into())
}
