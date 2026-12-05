//! 大图视图，与主程序默认档大图同一个样子：格子几何（共享 icon_grid_geometry）、图标占图标槽的 68%、
//! 缩略图占满槽、名字居中中间省略、选中 / 悬停样式。只排视口附近的格子行，行按序号保留控件状态。

use bennu_theme::controls::full_name_bubble;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icon_grid_geometry::{
    grid_gap, icon_label_spacing, label_height, label_line_height, label_size, row_height,
    tile_padding_horizontal, tile_padding_vertical, tile_visual_height, tile_width,
    ICON_GRID_CONTENT_PADDING, ICON_GRID_LABEL_SIZE,
};
use bennu_theme::icons::IconTone;
use bennu_theme::keyed_rows::keyed_rows;
use bennu_theme::measured_text::measured_middle_ellipsized_centered_text_with_hint;
use bennu_theme::scroll_report::report_scroll;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::styles::{
    base_text_color, enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction,
    hovered_row_style, selected_row_style,
};
use file_core::entry::DirectoryEntry;
use iced::widget::{container, mouse_area, scrollable, Column, Row, Space, Stack};
use iced::{alignment, Alignment, Element, Length, Theme};

use crate::picker_session::marquee::AreaPoint;
use crate::picker_session::scrollbar::{scroll_id, scrollbar_report};
use crate::picker_session::{
    PickerSession, SelectionGesture, SessionMessage, SessionScrollRegion, ICON_GRID_EDGE,
};

use super::entry_icon::IconLook;
use super::smooth_scroll_for;

/// 图标在图标槽里占的比例（主程序 `FileEntryIconDensity::Grid`）。
const ICON_SCALE: f32 = 0.68;
/// 选不了的条目变淡（与列表同）。
const DIMMED_OPACITY: f32 = 0.55;

pub(super) fn icon_grid_body(
    session: &PickerSession,
    icons: FileIconStyle,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    if session.rows().is_empty() {
        return container(
            bennu_preview::panel_text::readable_text(super::empty_message(session))
                .size(ICON_GRID_LABEL_SIZE),
        )
        .padding(ICON_GRID_CONTENT_PADDING)
        .width(Length::Fill)
        .into();
    }
    let column_count = session.icon_grid_column_count().max(1);
    let window = session.icon_grid_row_window();
    let entries = session.rows();
    let mut visible = Vec::with_capacity(window.end.saturating_sub(window.start));
    for grid_row in window.start..window.end {
        let first = grid_row * column_count;
        let last = (first + column_count).min(entries.len());
        let mut tiles = Row::new()
            .spacing(grid_gap(ICON_GRID_EDGE))
            .align_y(Alignment::Start)
            .height(Length::Fixed(row_height(ICON_GRID_EDGE)));
        for row in &entries[first..last] {
            tiles = tiles.push(tile(session, icons, &row.entry, emit.clone()));
        }
        visible.push((grid_row as u64, tiles.into()));
    }
    let content = Column::new()
        .padding([0.0, ICON_GRID_CONTENT_PADDING])
        .width(Length::Fill)
        .push(spacer(ICON_GRID_CONTENT_PADDING + window.before_height))
        .push(keyed_rows(visible))
        .push(spacer(window.after_height + ICON_GRID_CONTENT_PADDING));

    let region = SessionScrollRegion::List;
    let smooth = smooth_scroll_for(region);
    let scroller = scrollable(smooth.capture(content))
        .id(scroll_id(session.request_path(), region))
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style);
    super::with_marquee(
        session,
        region,
        report_scroll(
            smooth.drive(enhanced_scrollbar(scroller, ScrollbarAxis::Vertical)),
            session.icon_grid_scroll_quiet(&window),
            scrollbar_report(region),
        ),
    )
}

fn spacer(height: f32) -> Element<'static, SessionMessage> {
    Space::new().height(Length::Fixed(height.max(0.0))).into()
}

fn tile(
    session: &PickerSession,
    icons: FileIconStyle,
    entry: &DirectoryEntry,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let selected = session.entry_highlighted(entry.path());
    let hovered = session.entry_hovered(entry.path());
    let opacity = if session.entry_dimmed(entry) {
        DIMMED_OPACITY
    } else {
        1.0
    };
    let icon_look = IconLook {
        style: icons,
        tone: if selected {
            IconTone::Selected
        } else {
            IconTone::Normal
        },
        open: false,
    };
    let name = entry.name().to_string_lossy().into_owned();
    let label = container(measured_middle_ellipsized_centered_text_with_hint(
        name.clone(),
        label_size(ICON_GRID_EDGE),
        label_line_height(ICON_GRID_EDGE),
        full_name_bubble(name),
    ))
    .style(move |theme: &Theme| {
        let color = match (selected, hovered) {
            (true, _) => selected_row_style(theme).text_color,
            (false, true) => hovered_row_style(theme).text_color,
            (false, false) => None,
        }
        .unwrap_or_else(|| base_text_color(theme))
        .scale_alpha(opacity);
        container::Style {
            text_color: Some(color),
            ..container::Style::default()
        }
    })
    .width(Length::Fill)
    .height(Length::Fixed(label_height(ICON_GRID_EDGE)));

    let content = container(
        Column::new()
            .align_x(Alignment::Center)
            .spacing(icon_label_spacing(ICON_GRID_EDGE))
            .push(tile_icon(session, entry, icon_look, opacity))
            .push(label),
    )
    .padding(iced::Padding {
        top: tile_padding_vertical(ICON_GRID_EDGE),
        right: tile_padding_horizontal(ICON_GRID_EDGE),
        bottom: tile_padding_vertical(ICON_GRID_EDGE),
        left: tile_padding_horizontal(ICON_GRID_EDGE),
    })
    .width(Length::Fixed(tile_width(ICON_GRID_EDGE)))
    .height(Length::Fixed(tile_visual_height(ICON_GRID_EDGE)))
    .style(move |theme: &Theme| match (selected, hovered) {
        (true, _) => selected_row_style(theme),
        (false, true) => hovered_row_style(theme),
        (false, false) => container::Style::default(),
    });

    let path = entry.path().to_path_buf();
    mouse_area(content)
        .on_enter(emit(SessionMessage::EntryHovered { path: path.clone() }))
        .on_exit(emit(SessionMessage::EntryHoverLeft { path: path.clone() }))
        .on_press(emit(SessionMessage::EntryClicked {
            path: path.clone(),
            gesture: SelectionGesture::Replace,
        }))
        .on_right_press(emit(SessionMessage::EntryRightClicked {
            path: path.clone(),
            at: AreaPoint { x: 0.0, y: 0.0 },
        }))
        .on_double_click(emit(SessionMessage::EntryDoubleClicked { path }))
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// 图标槽；标签圆点叠在右上角（名字是多行居中的，放不下，与主程序同）。
fn tile_icon(
    session: &PickerSession,
    entry: &DirectoryEntry,
    icon_look: IconLook,
    opacity: f32,
) -> Element<'static, SessionMessage> {
    let edge = ICON_GRID_EDGE as f32;
    let icon =
        super::entry_icon::entry_icon(session, entry, icon_look, opacity, edge, edge * ICON_SCALE);
    let Some(dots) = bennu_preview::tag_looks::tag_dots(entry) else {
        return icon;
    };
    Stack::with_children([
        icon,
        container(dots)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Right)
            .align_y(alignment::Vertical::Top)
            .into(),
    ])
    .width(Length::Fixed(edge))
    .height(Length::Fixed(edge))
    .into()
}
