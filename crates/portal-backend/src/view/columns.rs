//! 多栏（访达式栏链）视图，与主程序默认档多栏同一个样子：横向栏容器（固定可见 3 栏等宽、超出横向滚动）+
//! 每栏只排视口附近条目的纵向滚动（图标或缩略图 + 中间省略的名字 + 文件夹行尾 chevron）。视觉词汇（样式、
//! 图标、几何）全部来自 bennu-theme 共享层。

use bennu_theme::column_geometry::{
    ColumnEntryGeometry, COLUMN_ENTRY_ICON_SIZE, COLUMN_PADDING, COLUMN_THUMBNAIL_SIZE,
};
use bennu_theme::controls::full_name_bubble;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::{themed_icon, IconSymbol, IconTone};
use bennu_theme::keyed_rows::keyed_rows;
use bennu_theme::list_rows::{selected_row_style_for_run, SelectionRunPosition};
use bennu_theme::measured_text::measured_middle_ellipsized_text_with_hint;
use bennu_theme::scroll_report::report_scroll;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::styles::{
    base_text_color, enhanced_horizontal_scrollbar_direction, enhanced_scrollbar_style,
    enhanced_vertical_scrollbar_direction, hovered_row_style, open_child_row_style,
    selected_row_style, subtle_border_color,
};
use file_core::entry::{DirectoryEntry, FileKind};
use iced::widget::{container, mouse_area, row, scrollable, Space};
use iced::{alignment, Element, Length, Theme};

use crate::picker_session::marquee::AreaPoint;
use crate::picker_session::scrollbar::{scroll_id, scrollbar_on_scroll, scrollbar_report};
use crate::picker_session::{
    PickerSession, SelectionGesture, SessionMessage, SessionScrollRegion, COLUMNS_SCALE,
    MIN_LANE_WIDTH,
};

use super::smooth_scroll_for;

/// 选不了的条目变淡（与列表同）。
const DIMMED_OPACITY: f32 = 0.55;
/// 空栏占位数：与主软件 DEFAULT_VISIBLE_COLUMN_COUNT 同值。
const MIN_VISIBLE_LANES: usize = 3;

/// 多栏主体：横向栏容器 + 逐栏。栏宽由会话按栏容器视口宽给出
/// （÷ 可见栏数，最小 96；首帧探针未回时按估算基准）。
pub(super) fn columns_body(
    session: &PickerSession,
    icons: FileIconStyle,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let lane_width = session.columns_lane_width();
    let lane_count = session.columns_chain().len();
    // 与主软件同规则：可见栏数 = max(栏链长， 3)，空档用空栏占位，
    // 否则首屏只有一条孤栏、窗口右侧大片空白。
    let visible_lane_count = lane_count.max(MIN_VISIBLE_LANES);
    let mut rail = row![].height(Length::Fill);
    for lane in 0..visible_lane_count {
        if lane > 0 {
            // 1px 栏间分隔线（subtle 边框色）。
            rail = rail.push(
                container(Space::new().height(Length::Fill))
                    .width(Length::Fixed(1.0))
                    .height(Length::Fill)
                    .style(|theme: &Theme| container::Style {
                        background: Some(subtle_border_color(theme).into()),
                        ..container::Style::default()
                    }),
            );
        }
        if lane < lane_count {
            rail = rail.push(lane_view(session, icons, lane, lane_width, emit.clone()));
        } else {
            rail = rail.push(empty_lane(lane_width));
        }
    }

    let region = SessionScrollRegion::ColumnsRail;
    let smooth = smooth_scroll_for(region);
    let scroller = scrollable(smooth.capture(rail))
        .id(scroll_id(session.request_path(), region))
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(enhanced_horizontal_scrollbar_direction())
        .style(enhanced_scrollbar_style)
        .on_scroll(scrollbar_on_scroll(region));
    smooth.drive(enhanced_scrollbar(scroller, ScrollbarAxis::Horizontal))
}

/// 空栏占位：无行、无交互，仅撑出等宽栏面（主软件 empty_column 同构）。
fn empty_lane(lane_width: f32) -> Element<'static, SessionMessage> {
    container(Space::new().height(Length::Fill))
        .width(Length::Fixed(lane_width.max(MIN_LANE_WIDTH)))
        .height(Length::Fill)
        .into()
}

/// 单栏：只排视口附近的条目（与主程序同一套行槽几何与余量），上下用占位撑出总高。
fn lane_view(
    session: &PickerSession,
    icons: FileIconStyle,
    lane: usize,
    lane_width: f32,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let geometry = ColumnEntryGeometry::for_scale(COLUMNS_SCALE);
    let window = session.lane_row_window(lane);
    let entries: Vec<&DirectoryEntry> = session.column_entries_iter(lane).collect();
    let highlighted = |index: usize| {
        entries
            .get(index)
            .is_some_and(|entry| session.columns_entry_highlighted(lane, entry.path()))
    };
    let slot_gap = iced::Padding {
        bottom: geometry.content_spacing,
        ..iced::Padding::ZERO
    };
    let mut visible = Vec::with_capacity(window.end.saturating_sub(window.start));
    for (index, entry) in entries
        .iter()
        .enumerate()
        .take(window.end)
        .skip(window.start)
    {
        let run = highlighted(index).then(|| {
            SelectionRunPosition::from_neighbors(
                index.checked_sub(1).is_some_and(highlighted),
                highlighted(index + 1),
            )
        });
        let row = lane_entry_row(session, icons, lane, entry, run, emit.clone());
        visible.push((
            index as u64,
            container(row).width(Length::Fill).padding(slot_gap).into(),
        ));
    }
    let content = iced::widget::Column::new()
        .padding(COLUMN_PADDING)
        .width(Length::Fill);
    let content = if entries.is_empty() && session.column_listed(lane) {
        // 空文件夹（读完了才说，还在读时空着）：与主程序栏里同一句。
        content.push(
            container(
                bennu_preview::panel_text::readable_text(super::empty_message(session))
                    .size(geometry.text_size),
            )
            .padding(geometry.entry_padding)
            .width(Length::Fill),
        )
    } else {
        content
            .push(Space::new().height(Length::Fixed(window.before_height.max(0.0))))
            .push(keyed_rows(visible))
            .push(Space::new().height(Length::Fixed(window.after_height.max(0.0))))
    };

    let region = SessionScrollRegion::ColumnsLane(lane);
    let smooth = smooth_scroll_for(region);
    let scroller = scrollable(smooth.capture(content))
        .id(scroll_id(session.request_path(), region))
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style);
    let scrolled = super::with_marquee(
        session,
        region,
        report_scroll(
            smooth.drive(enhanced_scrollbar(scroller, ScrollbarAxis::Vertical)),
            session.lane_scroll_quiet(lane, &window),
            scrollbar_report(region),
        ),
    );
    container(scrolled)
        .width(Length::Fixed(lane_width.max(MIN_LANE_WIDTH)))
        .height(Length::Fill)
        .into()
}

/// 一行：图标或缩略图 + 中间省略的名字 + 文件夹行尾的 chevron（主程序 `column_entry_row` 同样子）。
/// 样式优先级与主程序一致：选中 > 悬停 > 已打开的子栏。
fn lane_entry_row(
    session: &PickerSession,
    icons: FileIconStyle,
    lane: usize,
    entry: &DirectoryEntry,
    selection_run: Option<SelectionRunPosition>,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let geometry = ColumnEntryGeometry::for_scale(COLUMNS_SCALE);
    let hovered = session.entry_hovered(entry.path());
    let open_child = session
        .columns_chain()
        .get(lane + 1)
        .map(std::path::PathBuf::as_path)
        == Some(entry.path());
    let opacity = if session.entry_dimmed(entry) {
        DIMMED_OPACITY
    } else {
        1.0
    };
    let tone = if selection_run.is_some() {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    let name = entry.name().to_string_lossy().into_owned();
    let name = container(measured_middle_ellipsized_text_with_hint(
        name.clone(),
        geometry.text_size,
        full_name_bubble(name),
    ))
    .style(move |theme: &Theme| {
        let color = match (selection_run, hovered, open_child) {
            (Some(_), _, _) => selected_row_style(theme).text_color,
            (None, true, _) => hovered_row_style(theme).text_color,
            (None, false, true) => open_child_row_style(theme).text_color,
            (None, false, false) => None,
        }
        .unwrap_or_else(|| base_text_color(theme))
        .scale_alpha(opacity);
        container::Style {
            text_color: Some(color),
            ..container::Style::default()
        }
    })
    .width(Length::Fill);
    let trailing: Element<'static, SessionMessage> = if entry.followed_kind() == FileKind::Directory
    {
        themed_icon(IconSymbol::ChevronRight, tone, geometry.chevron_icon_size).into()
    } else {
        Space::new()
            .width(Length::Fixed(geometry.chevron_icon_size))
            .into()
    };
    let content = row![
        super::entry_icon::entry_icon(
            session,
            entry,
            super::entry_icon::IconLook {
                style: icons,
                tone,
                open: open_child,
            },
            opacity,
            COLUMN_THUMBNAIL_SIZE,
            COLUMN_ENTRY_ICON_SIZE
        ),
        name
    ]
    .push(bennu_preview::tag_looks::tag_dots(entry))
    .push(trailing)
    .spacing(geometry.entry_spacing)
    .align_y(alignment::Vertical::Center);
    let surface = container(content)
        .padding(geometry.entry_padding)
        .width(Length::Fill)
        .height(Length::Fixed(geometry.entry_height))
        .center_y(Length::Fixed(geometry.entry_height))
        .style(
            move |theme: &Theme| match (selection_run, hovered, open_child) {
                (Some(run), _, _) => selected_row_style_for_run(run)(theme),
                (None, true, _) => hovered_row_style(theme),
                (None, false, true) => open_child_row_style(theme),
                (None, false, false) => container::Style::default(),
            },
        );
    let path = entry.path().to_path_buf();
    mouse_area(surface)
        .on_enter(emit(SessionMessage::EntryHovered { path: path.clone() }))
        .on_exit(emit(SessionMessage::EntryHoverLeft { path: path.clone() }))
        .on_press(emit(SessionMessage::ColumnEntryClicked {
            lane,
            path: path.clone(),
            gesture: SelectionGesture::Replace,
        }))
        .on_right_press(emit(SessionMessage::EntryRightClicked {
            path: path.clone(),
            at: AreaPoint { x: 0.0, y: 0.0 },
        }))
        .on_double_click(emit(SessionMessage::ColumnEntryDoubleClicked {
            lane,
            path,
        }))
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}
