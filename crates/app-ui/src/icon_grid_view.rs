use std::path::Path;

use file_core::DirectoryEntry;
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{button, container, mouse_area, scrollable, Column, Row, Space, Stack};
use iced::{Alignment, Element, Length};

use crate::app::panes::{BrowserPaneView, DirectoryContentAvailability};
use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::app::FileBrowser;
use crate::appearance::{
    enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction, group_header_style,
    icon_grid_expansion_panel_style, icon_svg_style, list_panel_style,
};
use crate::column_entry_bounds::track_column_entry_bounds;
use crate::file_drag_hit_test_bounds::FileDragHitTestMarker;
use crate::file_drag_hit_test_marker::track_file_drag_hit_test_marker;
use crate::file_entry_view::{
    entry_text_input_style, entry_thumbnail_or_icon, FileEntryIconDensity, FileEntryVisualState,
};
use crate::formatting::{empty_location, EmptyLocation};
use crate::icon_grid_geometry::{
    grid_gap, icon_label_spacing, label_height, label_line_height, label_size, row_height,
    tile_padding_horizontal, tile_padding_vertical, tile_visual_height, tile_width,
    ICON_GRID_CONTENT_PADDING, ICON_GRID_LABEL_SIZE,
};
use crate::icon_grid_layout::{
    IconGridBandLayout, IconGridCell, IconGridFlowSegment, IconGridGroupHeaderLayout,
    IconGridPanelLayout, IconGridPanelStatus, IconGridRowsLayout, ICON_GRID_GROUP_HEADER_HEIGHT,
    ICON_GRID_STATUS_HEIGHT,
};
use crate::input_blocking_space::input_blocking_space;
use crate::model::{
    BlankArea, IconGridExpansionAnchor, IconGridViewport, Message, ScrollbarRegion,
};
use crate::view::{pane_blank_area, pane_waiting, rename_field, rename_input_id};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::inline_text_field;
use bennu_theme::controls::{full_name_bubble, icon_button_style, tooltip, tooltip_bubble};
use bennu_theme::icons::rotated_chevron_right_view;
use bennu_theme::keyed_rows::keyed_rows;
use bennu_theme::measured_text::{
    measured_middle_ellipsized_centered_emphasized_text,
    measured_middle_ellipsized_centered_text_with_hint,
};
use bennu_theme::scroll_report::report_scroll;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::typography::{BOLD, CAPTION_SIZE, HEADING_SIZE};
use bennu_theme::virtual_range::both_quiet;

const GRID_PADDING: f32 = ICON_GRID_CONTENT_PADDING;
const DISCLOSURE_BUTTON_SIZE: f32 = 24.0;
const DISCLOSURE_ICON_SIZE: f32 = 14.0;
const PANEL_INDICATOR_SIZE: f32 = 14.0;
const ICON_GRID_NAME_TOOLTIP_WIDTH: f32 = 320.0;
/// 分组标题条字号:与列表组头同族的 12px 面板 chrome 文字。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IconGridPanelInput {
    Interactive,
    VisualOnly,
}

pub(crate) fn icon_grid_view<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
) -> Element<'a, Message> {
    let pane_id = pane.id;
    // 空目录但目标正在传入时按有内容渲染,占位格子顶掉「No items」提示。
    let has_incoming = pane.current_directory().is_some_and(|directory| {
        !crate::transfer_placeholders::IncomingPlaceholders::of(&browser.operation_queue, directory)
            .is_empty()
    });
    // 分组索引栏数据与根面板 flow 同源派生;Pending/空目录无组头段。
    let mut rail_entries = Vec::new();
    // 排好的格子盖得住视口的偏移范围：没按视口排（加载中、空目录）时每次变化都要知道。
    let mut covered = 0.0..0.0;
    let mut waiting = None;
    let content: Element<'a, Message> = match pane.current_directory_content() {
        DirectoryContentAvailability::Pending => Space::new().height(Length::Fill).into(),
        DirectoryContentAvailability::Available([]) if !has_incoming => {
            match empty_location(pane.location) {
                EmptyLocation::Message(text) => grid_message(text),
                EmptyLocation::Waiting(label) => {
                    waiting = Some(label);
                    Space::new().height(Length::Fill).into()
                }
            }
        }
        DirectoryContentAvailability::Available(_) => {
            let layout = browser.icon_grid_layout_for_pane(pane);
            rail_entries = layout.root().file_group_rail_entries();
            covered = crate::icon_grid_geometry::covered_grid_offsets(
                pane.icon_grid_viewport,
                browser.user_config().icons_icon_edge(),
                layout.total_height(),
            );
            render_panel(
                browser,
                pane,
                layout.root(),
                pane.icon_grid_viewport,
                0.0,
                layout.total_height(),
                IconGridPanelInput::Interactive,
                0,
            )
        }
    };
    let rail_visible = crate::model::file_group_rail_visible(&rail_entries);
    let quiet = if browser.selection_marquee.is_some() {
        // 框选跟着每一帧的位置走。
        0.0..0.0
    } else if rail_visible {
        both_quiet(
            covered,
            crate::model::active_file_group_span(&rail_entries, pane.icon_grid_viewport.offset_y),
        )
    } else {
        covered
    };
    let scrollbar_region = ScrollbarRegion::PaneIcons(pane_id);
    let smooth = smooth_scroll(&scrollbar_region);
    let grid_scroll = scrollable(smooth.capture(content))
        .id(smooth_scroll_id(&scrollbar_region))
        .direction(enhanced_vertical_scrollbar_direction())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(enhanced_scrollbar_style);
    let grid_scroll = report_scroll(
        smooth.drive(enhanced_scrollbar(grid_scroll, ScrollbarAxis::Vertical)),
        quiet,
        move |position, motion| {
            Message::IconGridScrolled(pane_id, position.offset.y, position.bounds, motion)
        },
    );

    let pane_surface: Element<'a, Message> = container(grid_scroll)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(list_panel_style)
        .into();
    let pane_surface = match waiting {
        Some(label) => pane_waiting(pane_surface, label, 0.0),
        None => pane_surface,
    };
    // 索引栏叠层:分组开启且组数 ≥2 时挂上;当前可视区顶部所在组由
    // flow 派生的 offsets 与视口偏移在渲染期推得,不占持久状态。
    let pane_surface: Element<'a, Message> = if rail_visible {
        let active_group =
            crate::model::active_file_group_index(&rail_entries, pane.icon_grid_viewport.offset_y);
        Stack::with_children([
            pane_surface,
            crate::file_grouping_rail::file_grouping_rail_view(
                &rail_entries,
                active_group,
                pane.id,
            ),
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        pane_surface
    };

    pane_blank_area(&pane, pane_surface)
}

fn start_cell_index(rows: &IconGridRowsLayout, row: usize) -> usize {
    row.saturating_mul(rows.column_count).min(rows.cell_count())
}

fn render_panel<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    panel: &IconGridPanelLayout<'a>,
    viewport: IconGridViewport,
    panel_top: f32,
    clip_bottom: f32,
    input: IconGridPanelInput,
    depth: usize,
) -> Element<'a, Message> {
    let mut content = Column::new().spacing(0).width(Length::Fill);
    let mut cursor = 0.0;

    if panel.status == IconGridPanelStatus::Loaded {
        for segment in &panel.flow {
            content = content.push(vertical_spacer(segment.top() - cursor));
            content = match segment {
                IconGridFlowSegment::Rows(rows) => content.push(render_rows(
                    browser,
                    pane,
                    rows,
                    viewport,
                    panel_top,
                    clip_bottom,
                    input,
                )),
                IconGridFlowSegment::Band(band) => content.push(render_band(
                    browser,
                    pane,
                    band,
                    viewport,
                    panel_top,
                    clip_bottom,
                    input,
                    depth + 1,
                )),
                IconGridFlowSegment::GroupHeader(header) => {
                    content.push(render_group_header(header))
                }
            };
            cursor = segment.top() + segment.height();
        }
    } else {
        content = content
            .push(vertical_spacer(GRID_PADDING))
            .push(panel_status(panel.status));
        cursor = GRID_PADDING + ICON_GRID_STATUS_HEIGHT;
    }

    content = content.push(vertical_spacer(panel.height - cursor));
    container(content)
        .width(Length::Fill)
        .height(Length::Fixed(panel.height))
        .into()
}

fn render_rows<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    rows: &IconGridRowsLayout<'a>,
    viewport: IconGridViewport,
    panel_top: f32,
    clip_bottom: f32,
    input: IconGridPanelInput,
) -> Element<'a, Message> {
    let icon_edge = browser.user_config().icons_icon_edge();
    let Some(visible) = rows.visible_rows(
        panel_top,
        clip_bottom,
        viewport,
        icon_edge,
        browser.main_window_height,
    ) else {
        return vertical_spacer(rows.height);
    };

    let mut content = Column::new()
        .spacing(0)
        .push(vertical_spacer(visible.before_height));
    let row_height = row_height(icon_edge);
    // 行按在这一段里的序号对应控件状态：窗口挪动时留下的格子不重排文字（见 `keyed_rows`）。
    let mut visible_rows = Vec::with_capacity(visible.end_row.saturating_sub(visible.start_row));
    for row_index in visible.start_row..visible.end_row {
        let start = start_cell_index(rows, row_index);
        let end = start
            .saturating_add(rows.column_count)
            .min(rows.cell_count());
        let mut row = Row::new()
            .spacing(grid_gap(icon_edge))
            .align_y(Alignment::Start)
            .height(Length::Fixed(row_height));
        for cell in (start..end).filter_map(|index| rows.cell(index)) {
            match cell {
                // 展开锚点以条目数组下标为键,格子自带真实下标:分组重排
                // 后按格子顺序计数会错位,这里直接消费格子携带的下标。
                IconGridCell::Entry(cell) => {
                    row = row.push(icon_grid_entry(
                        browser,
                        pane,
                        rows.directory,
                        cell.entry_index,
                        cell.entry,
                        cell.transfer,
                        input,
                    ));
                }
                IconGridCell::Placeholder(placeholder) => {
                    row = row.push(
                        crate::transfer_placeholder_view::transfer_placeholder_grid_cell(
                            placeholder,
                            browser.user_config().file_icon_style,
                            icon_edge,
                        ),
                    );
                }
            }
        }
        visible_rows.push((row_index as u64, row.into()));
    }
    content = content
        .push(keyed_rows(visible_rows))
        .push(vertical_spacer(visible.after_height));
    container(content)
        .padding([0, GRID_PADDING as u16])
        .width(Length::Fill)
        .height(Length::Fixed(rows.height))
        .into()
}

/// 分组标题条:全宽纯静态容器,不包 mouse_area、不发消息——天然
/// 无 hover/选中态、不进交互集合,数量直接拼接数字。视觉与列表组头
/// 同族(共用同一 container 样式)。标题是构造时本地化的成品 String,
/// readable_text 的 String 分支不查词条、只负责文本整形。
fn render_group_header<'a>(header: &IconGridGroupHeaderLayout) -> Element<'a, Message> {
    container(
        Row::new()
            .push(
                readable_text(header.title.clone())
                    .size(HEADING_SIZE)
                    .font(BOLD),
            )
            .push(readable_text(format!("({})", header.count)).size(CAPTION_SIZE))
            .spacing(4)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(ICON_GRID_GROUP_HEADER_HEIGHT))
    .center_y(Length::Fixed(ICON_GRID_GROUP_HEADER_HEIGHT))
    .width(Length::Fill)
    .style(group_header_style)
    .into()
}

fn render_band<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    band: &IconGridBandLayout<'a>,
    viewport: IconGridViewport,
    parent_top: f32,
    parent_clip_bottom: f32,
    parent_input: IconGridPanelInput,
    depth: usize,
) -> Element<'a, Message> {
    let input = if parent_input == IconGridPanelInput::Interactive && band.interactive {
        IconGridPanelInput::Interactive
    } else {
        IconGridPanelInput::VisualOnly
    };
    let band_top = parent_top + band.top;
    let band_clip_bottom = (band_top + band.height).min(parent_clip_bottom);
    let panel = render_panel(
        browser,
        pane,
        &band.panel,
        viewport,
        band_top,
        band_clip_bottom,
        input,
        depth,
    );
    let icon_edge = browser.user_config().icons_icon_edge();
    let indicator_offset = GRID_PADDING
        + band.anchor_column as f32 * (tile_width(icon_edge) + grid_gap(icon_edge))
        + (tile_width(icon_edge) - PANEL_INDICATOR_SIZE) / 2.0;
    let indicator = Row::new()
        .push(Space::new().width(Length::Fixed(indicator_offset.max(0.0))))
        .push(rotated_chevron_right_view(-90.0, PANEL_INDICATOR_SIZE).style(icon_svg_style()))
        .width(Length::Fill)
        .height(Length::Fixed(GRID_PADDING));
    let surface: Element<'a, Message> = Stack::with_children([panel, indicator.into()])
        .width(Length::Fill)
        .height(Length::Fixed(band.natural_height))
        .into();
    let animated = container(surface)
        .width(Length::Fill)
        .height(Length::Fixed(band.height))
        .clip(true)
        .style(icon_grid_expansion_panel_style(depth));

    if input == IconGridPanelInput::VisualOnly {
        let blocked_band = track_file_drag_hit_test_marker(
            animated,
            FileDragHitTestMarker::BlockedDirectoryTarget { pane_id: pane.id },
        );
        return Stack::with_children([
            blocked_band,
            input_blocking_space(Length::Fill, Length::Fixed(band.height)),
        ])
        .width(Length::Fill)
        .height(Length::Fixed(band.height))
        .into();
    }

    let directory = band.directory.to_path_buf();
    track_file_drag_hit_test_marker(
        mouse_area(animated)
            .on_enter(Message::DropTargetHovered(pane.id, directory.clone()))
            .on_exit(Message::DropTargetHoverCleared(pane.id, directory.clone()))
            .on_press(Message::BlankPressed(
                pane.id,
                BlankArea::IconGridPanel(directory.clone()),
            ))
            .on_release(Message::DropTargetReleased(pane.id, directory.clone()))
            .on_right_press(Message::BlankAreaRightClicked(pane.id, directory.clone())),
        FileDragHitTestMarker::DirectoryTarget {
            pane_id: pane.id,
            directory,
        },
    )
}

fn icon_grid_entry<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    parent_directory: Option<&Path>,
    entry_index: usize,
    entry: &DirectoryEntry,
    transfer: Option<&crate::transfer_placeholders::TransferPlaceholder>,
    input: IconGridPanelInput,
) -> Element<'a, Message> {
    let visual_state = FileEntryVisualState::from_entry_context(pane, entry.path(), false);
    let content_modifier = browser.file_entry_content_modifier(entry.path());
    let icon_tone = visual_state.icon_tone();
    let icon_edge = browser.user_config().icons_icon_edge();
    let tile_width = tile_width(icon_edge);
    // 展开要锚在一个目录里：回收站这样不是目录的根面板，条目不在原地展开。
    let expansion_parent = parent_directory.filter(|_| entry.expands_as_directory());
    let is_expandable = expansion_parent.is_some();
    let disclosure =
        pane.current_directory()
            .zip(expansion_parent)
            .and_then(|(current_directory, _)| {
                browser.icon_grid_disclosure(pane.id, current_directory, entry.path())
            });
    let shows_disclosure = is_expandable
        && (pane.hovered_entry == Some(entry.path())
            || pane.is_path_selected(entry.path())
            || disclosure.is_some());

    let base_icon: Element<'a, Message> =
        crate::transfer_placeholder_view::entry_icon_with_transfer(
            container(entry_thumbnail_or_icon(
                browser,
                entry,
                icon_tone,
                false,
                FileEntryIconDensity::Grid(icon_edge),
            ))
            .width(Length::Fixed(icon_edge as f32))
            .height(Length::Fixed(icon_edge as f32))
            .center_x(Length::Fixed(icon_edge as f32))
            .center_y(Length::Fixed(icon_edge as f32))
            .into(),
            transfer,
            icon_edge as f32,
        );
    let icon: Element<'a, Message> =
        if let Some(expansion_parent) = expansion_parent.filter(|_| shows_disclosure) {
            let (rotation, is_open) = disclosure.unwrap_or((0.0, false));
            let disclosure_button = button(
                rotated_chevron_right_view(rotation, DISCLOSURE_ICON_SIZE).style(icon_svg_style()),
            )
            .on_press(Message::IconGridDirectoryToggled(
                pane.id,
                IconGridExpansionAnchor {
                    path: entry.path().to_path_buf(),
                    parent_directory: expansion_parent.to_path_buf(),
                    index: entry_index,
                },
            ))
            .padding(0)
            .width(Length::Fixed(DISCLOSURE_BUTTON_SIZE))
            .height(Length::Fixed(DISCLOSURE_BUTTON_SIZE))
            .style(icon_button_style);
            let label = if is_open {
                tr!("Collapse folder")
            } else {
                tr!("Expand folder")
            };
            let disclosure_button = tooltip(
                disclosure_button,
                tooltip_bubble(label),
                iced::widget::tooltip::Position::Bottom,
            );
            let disclosure_overlay = container(disclosure_button)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Horizontal::Right)
                .align_y(Vertical::Bottom);
            Stack::with_children([base_icon, disclosure_overlay.into()])
                .width(Length::Fixed(icon_edge as f32))
                .height(Length::Fixed(icon_edge as f32))
                .into()
        } else {
            base_icon
        };

    // 名字是多行居中的，标记放在图标上：标签圆点在右上角，git 字母在左上角（左下角是剪切、复制的角标）。
    let corners = [
        crate::tags::tag_dots(entry).map(|dots| (dots, Horizontal::Right)),
        browser
            .git_mark(entry)
            .map(|mark| crate::git_marks::git_mark_view(mark, label_size(icon_edge)))
            .map(|mark| (mark, Horizontal::Left)),
    ];
    let icon = if corners.iter().any(Option::is_some) {
        let overlays = corners.into_iter().flatten().map(|(mark, side)| {
            container(mark)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(side)
                .align_y(Vertical::Top)
                .into()
        });
        Stack::with_children(std::iter::once(icon).chain(overlays))
            .width(Length::Fixed(icon_edge as f32))
            .height(Length::Fixed(icon_edge as f32))
            .into()
    } else {
        icon
    };

    let label: Element<'a, Message> = if pane.renaming == Some(entry.path()) {
        rename_field(
            container(
                inline_text_field(&tr!("File name"), pane.rename_input)
                    .id(rename_input_id())
                    .on_input(Message::RenameInputChanged)
                    .on_submit(Message::RenameSelected)
                    .style(entry_text_input_style(content_modifier))
                    .padding(4)
                    .size(label_size(icon_edge))
                    .width(Length::Fill),
            )
            .height(Length::Fixed(label_height(icon_edge)))
            .clip(true),
            pane.rename_hint,
            browser.active_language(),
        )
    } else if let Some(search) = pane.location.search() {
        // 搜索结果：网格放不下所在文件夹和摘要，悬停总是给出完整信息。
        let detail = search.detail(entry.path());
        let name = entry.name().to_string_lossy().into_owned();
        let name_highlights = detail.map_or_else(Vec::new, |detail| detail.name_highlights.clone());
        tooltip(
            container(measured_middle_ellipsized_centered_emphasized_text(
                name,
                name_highlights,
                label_size(icon_edge),
                label_line_height(icon_edge),
            ))
            .style(visual_state.content_style(content_modifier))
            .width(Length::Fill)
            .height(Length::Fixed(label_height(icon_edge))),
            crate::search_result_text::search_result_tooltip(
                entry,
                detail,
                &browser.home_dir,
                ICON_GRID_NAME_TOOLTIP_WIDTH,
            ),
            iced::widget::tooltip::Position::Bottom,
        )
        .into()
    } else {
        let full_name = entry.name().to_string_lossy().into_owned();
        container(measured_middle_ellipsized_centered_text_with_hint(
            full_name.clone(),
            label_size(icon_edge),
            label_line_height(icon_edge),
            full_name_bubble(full_name),
        ))
        .style(visual_state.content_style(content_modifier))
        .width(Length::Fill)
        .height(Length::Fixed(label_height(icon_edge)))
        .into()
    };

    let tile = container(
        Column::new()
            .align_x(Alignment::Center)
            .spacing(icon_label_spacing(icon_edge))
            .push(icon)
            .push(label),
    )
    .padding(iced::Padding {
        top: tile_padding_vertical(icon_edge),
        right: tile_padding_horizontal(icon_edge),
        bottom: tile_padding_vertical(icon_edge),
        left: tile_padding_horizontal(icon_edge),
    })
    .width(Length::Fixed(tile_width))
    .height(Length::Fixed(tile_visual_height(icon_edge)));
    let tile = match visual_state.row_style_for_selection_run(None) {
        Some(style) => tile.style(style),
        None => tile,
    };
    if input == IconGridPanelInput::VisualOnly {
        return tile.into();
    }

    let area = mouse_area(tile)
        .on_enter(Message::EntryHovered(pane.id, entry.path().to_path_buf()))
        .on_exit(Message::EntryHoverCleared(
            pane.id,
            entry.path().to_path_buf(),
        ))
        .on_press(Message::FlatEntryClicked(
            pane.id,
            entry.path().to_path_buf(),
        ))
        .on_release(Message::EntryReleased(pane.id, entry.path().to_path_buf()))
        .on_right_press(Message::EntryRightClicked(
            pane.id,
            entry.path().to_path_buf(),
        ))
        .interaction(iced::mouse::Interaction::Pointer);
    let area = if entry.expands_as_directory() && pane.location.folder_entries_are_live() {
        area.on_middle_press(crate::model::entry_middle_press_message(pane.id, entry))
    } else {
        area
    };
    track_column_entry_bounds(area, pane.id, entry.path().to_path_buf())
}

/// 加载中不显示文字:目录通常瞬间加载完,文字一闪而过反而像闪烁。
fn panel_status_label(status: IconGridPanelStatus) -> String {
    match status {
        IconGridPanelStatus::Loading | IconGridPanelStatus::Loaded => String::new(),
        IconGridPanelStatus::Empty => tr!("No items"),
        IconGridPanelStatus::Error => tr!("Could not load folder"),
    }
}

fn panel_status(status: IconGridPanelStatus) -> Element<'static, Message> {
    container(readable_text(panel_status_label(status)).size(ICON_GRID_LABEL_SIZE))
        .width(Length::Fill)
        .height(Length::Fixed(ICON_GRID_STATUS_HEIGHT))
        .center_x(Length::Fill)
        .center_y(Length::Fixed(ICON_GRID_STATUS_HEIGHT))
        .into()
}

fn grid_message(message: String) -> Element<'static, Message> {
    container(readable_text(message).size(ICON_GRID_LABEL_SIZE))
        .padding(GRID_PADDING)
        .width(Length::Fill)
        .into()
}

fn vertical_spacer(height: f32) -> Element<'static, Message> {
    Space::new().height(Length::Fixed(height.max(0.0))).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_panel_shows_no_status_text() {
        assert_eq!(panel_status_label(IconGridPanelStatus::Loading), "");
        assert_eq!(panel_status_label(IconGridPanelStatus::Loaded), "");
    }

    #[test]
    fn empty_and_failed_panels_explain_their_state() {
        assert_eq!(panel_status_label(IconGridPanelStatus::Empty), "No items");
        assert_eq!(
            panel_status_label(IconGridPanelStatus::Error),
            "Could not load folder"
        );
    }
}
