//! 地址栏、搜索框放在哪条栏就是哪条栏的样子：顶部是标准控件；底部条里是一行高、字小一号、
//! 不描边的紧凑样子，沉在底部条里（用户 2026-12-07：放在底部的要和顶部不一样）。

use iced::widget::text::LineHeight;
use iced::widget::{container, text_input};
use iced::{Pixels, Theme};

use bennu_theme::address_bar::AddressBarMetrics;
use bennu_theme::controls::{compact_text_field_style, text_field, text_field_style, TextField};
use bennu_theme::styles::{address_bar_style, compact_address_bar_style};

use crate::model::Message;
use crate::toolbar::ToolbarBar;

#[derive(Clone, Copy)]
pub(crate) struct InputLook {
    pub(crate) metrics: AddressBarMetrics,
    pub(crate) field: fn(&Theme, text_input::Status) -> text_input::Style,
    /// 地址栏不编辑时面包屑底下的外框，和同一条栏里的输入框是同一个底。
    pub(crate) frame: fn(&Theme) -> container::Style,
}

impl InputLook {
    const TOP: Self = Self {
        metrics: AddressBarMetrics::STANDARD,
        field: text_field_style,
        frame: address_bar_style,
    };

    const BOTTOM: Self = Self {
        metrics: AddressBarMetrics::COMPACT,
        field: compact_text_field_style,
        frame: compact_address_bar_style,
    };

    pub(crate) fn of(bar: ToolbarBar) -> Self {
        match bar {
            ToolbarBar::Top => Self::TOP,
            ToolbarBar::Bottom => Self::BOTTOM,
        }
    }

    /// 这个样子的单行输入框：字号、行高、内边距、底色。
    pub(crate) fn text_field<'a>(&self, placeholder: &str, value: &str) -> TextField<'a, Message> {
        let metrics = self.metrics;
        text_field(placeholder, value)
            .size(metrics.text_size)
            .line_height(LineHeight::Absolute(Pixels(metrics.line_height)))
            .padding([metrics.padding_y, metrics.field_padding_x])
            .style(self.field)
    }
}
