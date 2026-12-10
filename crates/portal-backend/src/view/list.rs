//! 列表视图，与主程序默认档列表同一个样子：表头（名称 / 修改时间 / 大小 / 类型，点击排序）、
//! 行几何、条纹、悬停与连续选中的样式、缩略图槽、中间省略的名字；搜索结果里名字中搜到的字加粗，
//! 有正文摘要的名字下面多一行摘要。只排视口附近的行（`list_row_window`），行按在整个列表里的序号
//! 保留控件状态（`keyed_rows`）。

use std::ops::Range;
use std::rc::Rc;

use bennu_localization::WIDEST_FILE_SIZE;
use bennu_preview::formatting::{
    entry_kind_label, format_file_size, format_system_time, WIDEST_TIME,
};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::full_name_bubble;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::horizontal_overflow::{overflow_content, overflow_viewport, HorizontalOverflow};
use bennu_theme::icons::{rotated_chevron_right_view, IconTone};
use bennu_theme::keyed_rows::keyed_rows;
use bennu_theme::list_columns::{ColumnSizing, ListColumnSizing, ListColumns};
use bennu_theme::list_rows::{
    list_header_cell_style, list_header_style, selected_row_style_for_run,
    ListHeaderCellVisualState, SelectionRunPosition, LIST_COLUMN_GAP_WIDTH, LIST_CONTENT_PADDING,
    LIST_HEADER_CELL_HEIGHT, LIST_HEADER_PADDING, LIST_HEADER_SORT_ICON_SIZE,
    LIST_HEADER_TEXT_SIZE, LIST_ICON_SIZE, LIST_INDENT_WIDTH, LIST_ROW_HEIGHT, LIST_ROW_PADDING,
    LIST_ROW_SPACING, LIST_ROW_TEXT_SIZE, LIST_SNIPPET_LINE_HEIGHT, LIST_SNIPPET_TEXT_ALPHA,
    LIST_THUMBNAIL_SIZE, LIST_TOGGLE_ICON_SIZE, LIST_TOGGLE_WIDTH,
};
use bennu_theme::measured_text::{
    measured_end_ellipsized_text_with_hint, measured_middle_ellipsized_emphasized_text_with_hint,
    measured_middle_ellipsized_text_with_hint,
};
use bennu_theme::scroll_report::report_scroll;
use bennu_theme::scrollbar::enhanced_scrollbar_both;
use bennu_theme::styles::{
    base_text_color, enhanced_both_scrollbar_direction, enhanced_scrollbar_style,
    hovered_row_style, list_row_style, selected_row_style,
};
use bennu_theme::typography::{emphasized_spans, CAPTION_SIZE};
use file_core::entry::{DirectoryEntry, FileKind};
use file_core::{DirectoryMetadataAvailability, SortDirection};
use iced::widget::text::Wrapping;
use iced::widget::{button, container, mouse_area, rich_text, row, scrollable, Column, Space};
use iced::{Alignment, Color, Element, Length, Theme};

use crate::picker_session::marquee::AreaPoint;
use crate::picker_session::scrollbar::{scroll_id, scrollbar_report};
use crate::picker_session::{
    ListColumn, PickerRow, PickerSession, SelectionGesture, SessionMessage, SessionScrollRegion,
};

use super::entry_icon::IconLook;
use super::smooth_scroll_for;

/// 当前模式下选不了的条目整行变淡（与主程序剪切中的条目同一个淡法）。
const DIMMED_OPACITY: f32 = 0.55;

pub(super) fn list_body(
    session: &PickerSession,
    icons: FileIconStyle,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let window = session.list_row_window();
    let rows = session.rows();
    let sizing = column_sizing(session.list_columns());
    let highlighted = |index: usize| {
        rows.get(index)
            .is_some_and(|row| session.entry_highlighted(row.entry.path()))
    };
    let mut visible = Vec::with_capacity(window.end.saturating_sub(window.start));
    for (index, row) in rows.iter().enumerate().take(window.end).skip(window.start) {
        let run = highlighted(index).then(|| {
            SelectionRunPosition::from_neighbors(
                index.checked_sub(1).is_some_and(highlighted),
                highlighted(index + 1),
            )
        });
        visible.push((
            index as u64,
            list_row(session, &sizing, icons, index, row, run, emit.clone()),
        ));
    }
    let mut content = Column::new()
        .width(Length::Fill)
        .push(list_header(session, &sizing, emit));
    content = if rows.is_empty() {
        // 空文件夹：表头照常在，下面一行说明（主程序同）。
        content.push(
            container(readable_text(super::empty_message(session)).size(LIST_ROW_TEXT_SIZE))
                .padding(LIST_ROW_PADDING)
                .width(Length::Fill),
        )
    } else {
        content
            .push(vertical_spacer(window.before_height))
            .push(keyed_rows(visible))
            .push(vertical_spacer(window.after_height))
    };

    let region = SessionScrollRegion::List;
    let smooth = smooth_scroll_for(region);
    // 窄于各列最小宽度时内容比视口宽，横向滚动。
    let overflow = HorizontalOverflow::new(sizing);
    let scroller = scrollable(smooth.capture(overflow_content(overflow.clone(), content)))
        .id(scroll_id(session.request_path(), region))
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(enhanced_both_scrollbar_direction())
        .style(enhanced_scrollbar_style);
    let reported = super::with_marquee(
        session,
        region,
        report_scroll(
            smooth.drive(enhanced_scrollbar_both(scroller)),
            session.list_scroll_quiet(&window),
            scrollbar_report(region),
        ),
    );
    container(overflow_viewport(overflow, reported))
        .padding(LIST_CONTENT_PADDING)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|theme: &Theme| container::Style {
            text_color: Some(base_text_color(theme)),
            ..container::Style::default()
        })
        .into()
}

fn vertical_spacer(height: f32) -> Element<'static, SessionMessage> {
    Space::new().height(Length::Fixed(height.max(0.0))).into()
}

/// 和主程序列表同一套分宽：名称、位置窄了先让，时间、大小守住放得下最宽的值，类型守住表头。
fn column_sizing(columns: [ListColumn; 4]) -> Rc<ListColumnSizing> {
    ListColumnSizing::new(
        columns
            .into_iter()
            .map(|column| {
                let (weight, header) = (column.width(), column.label());
                match column {
                    // 名字前面：缩进（顶层为 0，但行里照样隔一个间距）、展开箭头、缩略图槽，各隔一个间距。
                    ListColumn::Name => ColumnSizing::name(
                        weight,
                        header,
                        LIST_TOGGLE_WIDTH + LIST_THUMBNAIL_SIZE + LIST_ROW_SPACING as f32 * 3.0,
                        LIST_ROW_TEXT_SIZE,
                    ),
                    ListColumn::Location => {
                        ColumnSizing::name(weight, header, 0.0, LIST_ROW_TEXT_SIZE)
                    }
                    ListColumn::Modified => ColumnSizing::detail(
                        weight,
                        header,
                        [WIDEST_TIME.to_owned()],
                        LIST_ROW_TEXT_SIZE,
                    ),
                    ListColumn::Size => ColumnSizing::detail(
                        weight,
                        header,
                        [WIDEST_FILE_SIZE.to_owned()],
                        LIST_ROW_TEXT_SIZE,
                    ),
                    ListColumn::Kind => {
                        ColumnSizing::detail(weight, header, [], LIST_ROW_TEXT_SIZE)
                    }
                }
            })
            .collect(),
        // 表头和行左右的内边距（两者一样）。
        f32::from(LIST_ROW_PADDING[1]) * 2.0,
    )
}

fn list_header(
    session: &PickerSession,
    sizing: &Rc<ListColumnSizing>,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let sort = session.active_sort();
    let header = session.list_columns().into_iter().fold(
        ListColumns::new(sizing.clone()),
        |header, column| {
            header.push(
                header_cell(
                    column,
                    sort.and_then(|sort| sort.direction_of(column)),
                    column
                        .sort_field()
                        .map(|_| emit(SessionMessage::SortColumnClicked { column })),
                ),
                column_gap(),
            )
        },
    );
    container(header)
        .padding(LIST_HEADER_PADDING)
        .width(Length::Fill)
        .style(list_header_style)
        .into()
}

/// `on_press`：能按这列排时点了排；「位置」列只是标题。
fn header_cell(
    column: ListColumn,
    sort_direction: Option<SortDirection>,
    on_press: Option<SessionMessage>,
) -> Element<'static, SessionMessage> {
    // 列的最小宽度里算了标题宽（连排序箭头），标题总放得下；不折行。
    let label: Element<'static, SessionMessage> = readable_text(column.label())
        .size(LIST_HEADER_TEXT_SIZE)
        .wrapping(Wrapping::None)
        .into();
    let content: Element<'static, SessionMessage> = match sort_direction {
        Some(direction) => row![label, sort_direction_indicator(direction)]
            .spacing(4)
            .align_y(Alignment::Center)
            .into(),
        None => label,
    };
    button(
        container(content)
            .padding([0, 6])
            .center_y(Length::Fill)
            .width(Length::Fill)
            .clip(true),
    )
    .padding(0)
    .width(Length::Fill)
    .height(Length::Fixed(LIST_HEADER_CELL_HEIGHT))
    .style(|theme: &Theme, status| {
        let state = match status {
            button::Status::Hovered | button::Status::Pressed => ListHeaderCellVisualState::Hovered,
            button::Status::Active | button::Status::Disabled => ListHeaderCellVisualState::Idle,
        };
        let cell = list_header_cell_style(state)(theme);
        button::Style {
            background: cell.background,
            text_color: cell.text_color.unwrap_or_else(|| base_text_color(theme)),
            border: cell.border,
            ..button::Style::default()
        }
    })
    .on_press_maybe(on_press)
    .into()
}

fn sort_direction_indicator(direction: SortDirection) -> Element<'static, SessionMessage> {
    let rotation = match direction {
        SortDirection::Ascending => -90.0,
        SortDirection::Descending => 90.0,
    };
    rotated_chevron_right_view(rotation, LIST_HEADER_SORT_ICON_SIZE)
        .style(bennu_theme::styles::icon_svg_style())
        .into()
}

fn column_gap() -> Element<'static, SessionMessage> {
    Space::new()
        .width(Length::Fixed(LIST_COLUMN_GAP_WIDTH))
        .into()
}

/// 一行：名称格（缩进、展开箭头、图标或缩略图、名字）+ 修改时间 + 大小 + 类型。
fn list_row(
    session: &PickerSession,
    sizing: &Rc<ListColumnSizing>,
    icons: FileIconStyle,
    index: usize,
    row: &PickerRow,
    selection_run: Option<SelectionRunPosition>,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let entry = &row.entry;
    let hovered = session.entry_hovered(entry.path());
    let opacity = if session.entry_dimmed(entry) {
        DIMMED_OPACITY
    } else {
        1.0
    };
    let icon_look = IconLook {
        style: icons,
        tone: if selection_run.is_some() {
            IconTone::Selected
        } else {
            IconTone::Normal
        },
        open: row.expand_progress > 0.0,
    };
    let metadata = entry.metadata();
    let metadata_known =
        metadata.filesystem_availability == DirectoryMetadataAvailability::Complete;
    let modified = metadata
        .modified
        .filter(|_| metadata_known)
        .map_or_else(|| "-".to_owned(), format_system_time);
    // 调用方不收这种格式、但能转换过去的文件：大小一栏写要转成什么（确认时先转换）。
    let size = if let Some(target) = session.conversion_target(entry) {
        bennu_localization::tr!("Convert to %1", target.extension().to_ascii_uppercase())
    } else if entry.kind() == FileKind::Directory || !metadata_known {
        "-".to_owned()
    } else {
        format_file_size(metadata.len)
    };
    let cells = session.list_columns().into_iter().fold(
        ListColumns::new(sizing.clone()),
        |cells, column| {
            let cell = match column {
                ListColumn::Name => name_cell(session, row, icon_look, opacity, emit.clone()),
                ListColumn::Location => location_cell(session, entry),
                ListColumn::Modified => text_cell(modified.clone()),
                ListColumn::Size => text_cell(size.clone()),
                ListColumn::Kind => text_cell(entry_kind_label(entry)),
            };
            cells.push(cell, column_gap())
        },
    );
    let cells = container(cells)
        .width(Length::Fill)
        .height(Length::Fixed(LIST_ROW_HEIGHT))
        .center_y(Length::Fixed(LIST_ROW_HEIGHT));

    let text_color = move |theme: &Theme| {
        match (selection_run, hovered) {
            (Some(_), _) => selected_row_style(theme).text_color,
            (None, true) => hovered_row_style(theme).text_color,
            (None, false) => None,
        }
        .unwrap_or_else(|| base_text_color(theme))
        .scale_alpha(opacity)
    };
    let snippet = session
        .search_match(entry.path())
        .and_then(|found| Some((found.snippet.as_deref()?, &found.snippet_highlights[..])));
    let body: Element<'static, SessionMessage> = match snippet {
        Some((snippet, highlights)) => Column::new()
            .push(cells)
            .push(snippet_line(row.depth, snippet, highlights, text_color))
            .into(),
        None => cells.into(),
    };
    let content = container(body).style(move |theme: &Theme| container::Style {
        text_color: Some(text_color(theme)),
        ..container::Style::default()
    });
    let stripe = list_row_style(row.depth, index);
    let height = session.list_row_full_height(row);
    let surface = container(content)
        .padding([LIST_ROW_PADDING[0], LIST_ROW_PADDING[1]])
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .center_y(Length::Fixed(height))
        .style(move |theme: &Theme| match (selection_run, hovered) {
            (Some(run), _) => selected_row_style_for_run(run)(theme),
            (None, true) => hovered_row_style(theme),
            (None, false) => stripe(theme),
        });
    let path = entry.path().to_path_buf();
    let area = mouse_area(surface)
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
        .interaction(iced::mouse::Interaction::Pointer);
    // 展开动画里行高按祖先进度裁；播完走普通路径，免得浮点残差在满高行底下留缝。
    if row.height_progress >= 1.0 {
        area.into()
    } else {
        container(area)
            .width(Length::Fill)
            .height(Length::Fixed(session.list_row_height(index)))
            .clip(true)
            .into()
    }
}

fn name_cell(
    session: &PickerSession,
    row: &PickerRow,
    icon_look: IconLook,
    opacity: f32,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let entry = &row.entry;
    let name = entry.name().to_string_lossy().into_owned();
    let highlights = session
        .search_match(entry.path())
        .map(|found| found.name_highlights.clone())
        .unwrap_or_default();
    let name_text = if highlights.is_empty() {
        measured_middle_ellipsized_text_with_hint(
            name.clone(),
            LIST_ROW_TEXT_SIZE,
            full_name_bubble(name),
        )
    } else {
        measured_middle_ellipsized_emphasized_text_with_hint(
            name.clone(),
            highlights,
            LIST_ROW_TEXT_SIZE,
            full_name_bubble(name),
        )
    };
    row![
        Space::new().width(Length::Fixed(row.depth as f32 * LIST_INDENT_WIDTH)),
        directory_toggle(row, emit),
        super::entry_icon::entry_icon(
            session,
            entry,
            icon_look,
            opacity,
            LIST_THUMBNAIL_SIZE,
            LIST_ICON_SIZE
        ),
        name_text,
    ]
    .push(bennu_preview::tag_looks::tag_dots(entry))
    .spacing(LIST_ROW_SPACING)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

/// 文件夹行首的展开箭头（随自己的展开进度转）；文件行留同宽空位，名字列对齐。
fn directory_toggle(
    row: &PickerRow,
    emit: impl Fn(SessionMessage) -> SessionMessage,
) -> Element<'static, SessionMessage> {
    if row.entry.followed_kind() != FileKind::Directory {
        return Space::new().width(Length::Fixed(LIST_TOGGLE_WIDTH)).into();
    }
    let icon = rotated_chevron_right_view(row.expand_progress * 90.0, LIST_TOGGLE_ICON_SIZE)
        .style(bennu_theme::styles::icon_svg_style());
    mouse_area(
        container(icon)
            .center_x(Length::Fixed(LIST_TOGGLE_WIDTH))
            .center_y(Length::Fixed(LIST_TOGGLE_WIDTH)),
    )
    .on_press(emit(SessionMessage::EntryExpandToggled {
        path: row.entry.path().to_path_buf(),
    }))
    .interaction(iced::mouse::Interaction::Pointer)
    .into()
}

/// 搜索结果所在的文件夹：家目录写成 `~`，太长从中间省略，悬停看全。
fn location_cell(
    session: &PickerSession,
    entry: &DirectoryEntry,
) -> Element<'static, SessionMessage> {
    let folder = entry.path().parent().unwrap_or(entry.path());
    let shown = match folder.strip_prefix(session.home_dir()) {
        Ok(inside) if inside.as_os_str().is_empty() => "~".to_owned(),
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => folder.display().to_string(),
    };
    measured_middle_ellipsized_text_with_hint(
        shown.clone(),
        LIST_ROW_TEXT_SIZE,
        full_name_bubble(shown),
    )
}

/// 名字下面的正文摘要：从名字文字的起点开始，铺到行尾，超出部分裁掉；比名字淡一些。
fn snippet_line(
    depth: usize,
    snippet: &str,
    highlights: &[Range<usize>],
    text_color: impl Fn(&Theme) -> Color + 'static,
) -> Element<'static, SessionMessage> {
    // 与名字列里名字文字的起点对齐：缩进、展开箭头槽、缩略图槽，名称格里每样后面隔一个行内间距。
    let name_start = depth as f32 * LIST_INDENT_WIDTH
        + LIST_TOGGLE_WIDTH
        + LIST_THUMBNAIL_SIZE
        + LIST_ROW_SPACING as f32 * 3.0;
    container(row![
        Space::new().width(Length::Fixed(name_start)),
        rich_text(emphasized_spans(snippet, highlights))
            .size(CAPTION_SIZE)
            .wrapping(Wrapping::None),
    ])
    .height(Length::Fixed(LIST_SNIPPET_LINE_HEIGHT))
    .width(Length::Fill)
    .clip(true)
    .style(move |theme: &Theme| container::Style {
        text_color: Some(text_color(theme).scale_alpha(LIST_SNIPPET_TEXT_ALPHA)),
        ..container::Style::default()
    })
    .into()
}

/// 一行字，放不下从末尾省略（开头的日期、数字留着），停一会儿看全文。
fn text_cell(text: String) -> Element<'static, SessionMessage> {
    measured_end_ellipsized_text_with_hint(text.clone(), LIST_ROW_TEXT_SIZE, full_name_bubble(text))
}
