//! 表格网格：SQLite 查询结果和 CSV 表格共用的画法——表头一行、数据行、两个方向的滑块。

use iced::widget::{column, container, row};
use iced::{Background, Element, Length};

use bennu_theme::measured_text::format_middle_ellipsized_text;
use bennu_theme::scrollbar::enhanced_scrollbar_both;
use bennu_theme::styles::{enhanced_both_scrollbar_direction, enhanced_scrollbar_style};
use bennu_theme::typography::CAPTION_SIZE;
use bennu_theme::ui_colors;

use crate::panel_text::readable_text;
use crate::scroll_wiring::ScrollRegionWiring;

const COLUMN_WIDTH: f32 = 170.0;
const CELL_MAX_CHARS: usize = 64;

/// `truncated_note` 有值时画在网格下面，说明只给了一部分行。
pub(crate) fn table_grid<'a, Message>(
    columns: &[String],
    rows: impl Iterator<Item = Vec<String>>,
    truncated_note: Option<String>,
    scroll: ScrollRegionWiring<'a, Message>,
) -> Element<'a, Message>
where
    Message: 'static,
{
    let mut grid = column![header_row(columns)].spacing(1);
    for values in rows {
        grid = grid.push(data_row(values));
    }
    let scroller = scroll.scrollable(grid.into(), |scroller| {
        enhanced_scrollbar_both(
            scroller
                .width(Length::Fill)
                .height(Length::Fill)
                .direction(enhanced_both_scrollbar_direction())
                .style(enhanced_scrollbar_style),
        )
    });

    match truncated_note {
        Some(note) => column![scroller, readable_text(note).size(CAPTION_SIZE)]
            .spacing(4)
            .height(Length::Fill)
            .into(),
        None => scroller,
    }
}

fn header_row<Message: 'static>(columns: &[String]) -> Element<'static, Message> {
    let mut header = row![].spacing(1);
    for column_name in columns {
        header = header.push(
            container(readable_text(ellipsized(column_name)))
                .width(Length::Fixed(COLUMN_WIDTH))
                .padding([5, 8])
                .style(header_cell_style),
        );
    }
    header.into()
}

fn data_row<Message: 'static>(values: Vec<String>) -> Element<'static, Message> {
    let mut data_row = row![].spacing(1);
    for value in values {
        data_row = data_row.push(
            container(readable_text(ellipsized(&value)))
                .width(Length::Fixed(COLUMN_WIDTH))
                .padding([4, 8]),
        );
    }
    data_row.into()
}

fn ellipsized(text: &str) -> String {
    format_middle_ellipsized_text(text, CELL_MAX_CHARS)
}

fn header_cell_style(theme: &iced::Theme) -> container::Style {
    let colors = ui_colors(theme);
    container::Style {
        background: Some(Background::Color(colors.surface_container_low)),
        ..container::Style::default()
    }
}
