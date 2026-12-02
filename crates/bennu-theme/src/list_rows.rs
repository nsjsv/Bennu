//! 列表视图的共同词汇：几何（默认档）、表头样式、连续选中的圆角。主程序列表与文件选择器的列表
//! 用这一份，两个窗口里的列表长得一样。

use iced::{Background, Border, Color, Theme};

use crate::styles::{base_text_color, button_hover_surface_color};
use crate::typography::{BODY_SIZE, CAPTION_SIZE};
use crate::ui_colors;

type ContainerStyle = iced::widget::container::Style;

/// 缩略图槽边长（默认档）。
pub const LIST_THUMBNAIL_SIZE: f32 = 22.0;
/// 类型图标边长（默认档），居中放在缩略图槽里。
pub const LIST_ICON_SIZE: f32 = 18.0;
pub const LIST_ROW_TEXT_SIZE: f32 = BODY_SIZE;
pub const LIST_HEADER_TEXT_SIZE: f32 = CAPTION_SIZE;
pub const LIST_HEADER_SORT_ICON_SIZE: f32 = 12.0;
pub const LIST_CONTENT_PADDING: iced::Padding = iced::Padding {
    top: 0.0,
    right: 6.0,
    bottom: 4.0,
    left: 6.0,
};
/// 行高贴着缩略图槽推出：缩略图不会撑出行，默认档也保持紧凑；上下各留这么多空隙。
pub const LIST_ROW_VERTICAL_INSET: f32 = 3.0;
pub const LIST_ROW_HEIGHT: f32 = LIST_THUMBNAIL_SIZE + 2.0 * LIST_ROW_VERTICAL_INSET;
/// 搜索结果名字下面那行正文摘要的高度（默认档）。跟摘要字号（`CAPTION_SIZE`）走，不跟行高走：
/// 行高贴着缩略图槽，行再矮，摘要也得放得下一行字。
pub const LIST_SNIPPET_LINE_HEIGHT: f32 = 18.0;
/// 摘要比名字淡一些，选中、悬停时跟着行的文字颜色走。
pub const LIST_SNIPPET_TEXT_ALPHA: f32 = 0.72;
/// 视口上下各多排这么多行。
pub const LIST_OVERSCAN_ROWS: usize = 16;
pub const LIST_ROW_PADDING: [u16; 2] = [0, 8];
pub const LIST_HEADER_PADDING: [u16; 2] = [4, 8];
pub const LIST_ROW_SPACING: u32 = 6;
pub const LIST_INDENT_WIDTH: f32 = 18.0;
pub const LIST_TOGGLE_WIDTH: f32 = 18.0;
pub const LIST_TOGGLE_ICON_SIZE: f32 = 14.0;
pub const LIST_HEADER_CELL_HEIGHT: f32 = 24.0;
pub const LIST_HEADER_HEIGHT: f32 = LIST_HEADER_CELL_HEIGHT + LIST_HEADER_PADDING[0] as f32 * 2.0;
pub const LIST_COLUMN_GAP_WIDTH: f32 = 5.0;

/// 列宽按比例分：每列的宽度是它占的份数，整行随窗口伸缩。
pub fn list_column_width(width: f32) -> iced::Length {
    iced::Length::FillPortion(width.round().clamp(1.0, u16::MAX as f32) as u16)
}

/// 选中行在一段连续选中里的位置：首尾行圆角，中间行直角，连起来是一整块。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionRunPosition {
    Single,
    First,
    Middle,
    Last,
}

impl SelectionRunPosition {
    pub fn from_neighbors(previous_selected: bool, next_selected: bool) -> Self {
        match (previous_selected, next_selected) {
            (false, false) => Self::Single,
            (false, true) => Self::First,
            (true, true) => Self::Middle,
            (true, false) => Self::Last,
        }
    }
}

pub fn selected_row_style_for_run(
    position: SelectionRunPosition,
) -> impl Fn(&Theme) -> ContainerStyle + Clone {
    move |theme| selected_row_appearance(theme, position)
}

fn selected_row_appearance(theme: &Theme, position: SelectionRunPosition) -> ContainerStyle {
    // 单行选中态直接用共享实现；连续选区只有首/中/尾圆角差异。
    if position == SelectionRunPosition::Single {
        return crate::styles::selected_row_style(theme);
    }
    let colors = ui_colors(theme);
    ContainerStyle {
        background: Some(Background::Color(colors.primary_container)),
        text_color: Some(colors.on_primary_container),
        border: Border {
            radius: selected_run_radius(position),
            ..Border::default()
        },
        ..ContainerStyle::default()
    }
}

fn selected_run_radius(position: SelectionRunPosition) -> iced::border::Radius {
    match position {
        SelectionRunPosition::Single => iced::border::Radius::new(8.0),
        SelectionRunPosition::First => iced::border::Radius::default().top(8.0),
        SelectionRunPosition::Middle => iced::border::Radius::default(),
        SelectionRunPosition::Last => iced::border::Radius::default().bottom(8.0),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListHeaderCellVisualState {
    Idle,
    Hovered,
    Dragged,
    DropTarget,
}

pub fn list_header_style(theme: &Theme) -> ContainerStyle {
    ContainerStyle {
        text_color: Some(base_text_color(theme)),
        ..ContainerStyle::default()
    }
}

/// 分组标题条:低调全宽标题,无背景无描边,仅用次要文字色与内容区
/// 分(表头同族的"面板 chrome"视觉)。列表组头行与大图组头条共用。
pub fn group_header_style(theme: &Theme) -> ContainerStyle {
    ContainerStyle {
        text_color: Some(ui_colors(theme).on_surface_variant),
        ..ContainerStyle::default()
    }
}

pub fn list_header_cell_style(
    state: ListHeaderCellVisualState,
) -> impl Fn(&Theme) -> ContainerStyle + Clone {
    move |theme| match state {
        ListHeaderCellVisualState::Idle => ContainerStyle::default(),
        ListHeaderCellVisualState::Hovered => ContainerStyle {
            background: Some(Background::Color(Color {
                a: 0.65,
                ..button_hover_surface_color(theme)
            })),
            text_color: Some(base_text_color(theme)),
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..ContainerStyle::default()
        },
        ListHeaderCellVisualState::Dragged | ListHeaderCellVisualState::DropTarget => {
            active_list_header_cell_style(theme, state)
        }
    }
}

fn active_list_header_cell_style(
    theme: &Theme,
    state: ListHeaderCellVisualState,
) -> ContainerStyle {
    let colors = ui_colors(theme);
    let accent = colors.primary;
    let is_drop_target = state == ListHeaderCellVisualState::DropTarget;
    let background = if is_drop_target {
        Background::Color(Color { a: 0.18, ..accent })
    } else {
        Background::Color(Color {
            a: 0.72,
            ..colors.primary_container
        })
    };
    let border = Border {
        color: if is_drop_target {
            Color { a: 0.92, ..accent }
        } else {
            Color { a: 0.58, ..accent }
        },
        width: 1.0,
        radius: 6.0.into(),
    };

    ContainerStyle {
        background: Some(background),
        text_color: Some(base_text_color(theme)),
        border,
        ..ContainerStyle::default()
    }
}

pub fn list_header_reorder_indicator_style(theme: &Theme) -> ContainerStyle {
    ContainerStyle {
        background: Some(Background::Color(ui_colors(theme).primary)),
        border: Border {
            radius: 999.0.into(),
            ..Border::default()
        },
        ..ContainerStyle::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_selection_run_positions_are_classified() {
        assert_eq!(
            SelectionRunPosition::from_neighbors(false, true),
            SelectionRunPosition::First
        );
        assert_eq!(
            SelectionRunPosition::from_neighbors(true, true),
            SelectionRunPosition::Middle
        );
        assert_eq!(
            SelectionRunPosition::from_neighbors(true, false),
            SelectionRunPosition::Last
        );
        assert_eq!(
            SelectionRunPosition::from_neighbors(false, false),
            SelectionRunPosition::Single
        );
    }

    #[test]
    fn static_header_is_clear_and_pointer_states_remain_visible() {
        for theme in [Theme::Light, Theme::Dark] {
            let header = list_header_style(&theme);
            assert!(header.background.is_none());
            assert_eq!(header.border.width, 0.0);
            assert!(header.text_color.is_some());

            let idle = list_header_cell_style(ListHeaderCellVisualState::Idle)(&theme);
            assert!(idle.background.is_none());
            let hovered = list_header_cell_style(ListHeaderCellVisualState::Hovered)(&theme);
            assert!(hovered.background.is_some());
            assert_eq!(hovered.border.width, 0.0);

            for state in [
                ListHeaderCellVisualState::Dragged,
                ListHeaderCellVisualState::DropTarget,
            ] {
                let active = list_header_cell_style(state)(&theme);
                assert!(active.background.is_some());
                assert_eq!(active.border.width, 1.0);
            }
        }
    }
}
