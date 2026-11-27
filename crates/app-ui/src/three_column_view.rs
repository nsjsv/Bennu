use std::path::{Path, PathBuf};

use file_core::DirectoryEntry;
use iced::widget::{container, mouse_area, row, scrollable, Column, Row, Space};
use iced::{Alignment, Element, Length};

use crate::app::panes::{BrowserPaneView, DirectoryContentAvailability};
use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::app::FileBrowser;
use crate::appearance::{
    column_browser_style, column_panel_style, column_resize_divider_style,
    enhanced_horizontal_scrollbar_direction, enhanced_scrollbar_style,
    enhanced_vertical_scrollbar_direction,
};
use crate::column_entry_bounds::track_column_entry_bounds;
use crate::config::ViewDensityLevel;
use crate::file_drag_hit_test_bounds::FileDragHitTestMarker;
use crate::file_drag_hit_test_marker::track_file_drag_hit_test_marker;
use crate::file_entry_presentation::SelectionRunPosition;
use crate::file_entry_view::{
    entry_text_input_style, entry_thumbnail_or_icon, themed_icon, FileEntryIconDensity,
    FileEntryVisualState,
};
use crate::formatting::empty_location_message;
use crate::input_blocking_space::input_blocking_space;
use crate::keyed_rows::keyed_rows;
use crate::model::{BrowserPaneId, ExpandedDirectoryStatus, Message, ScrollbarRegion};
use crate::view::{column_browser_scroll_id, pane_blank_area, rename_field, rename_input_id};
use crate::virtual_range::{
    covered_offsets, initial_virtual_range, virtual_range_for_viewport, VirtualRange,
};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{full_name_bubble, inline_text_field, normal_button};
use bennu_theme::icons::IconSymbol;
use bennu_theme::measured_text::measured_middle_ellipsized_text_with_hint;
use bennu_theme::scroll_report::report_scroll;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};

pub(crate) const COLUMN_RESIZE_DIVIDER_WIDTH: f32 = 5.0;
const COLUMN_RESIZE_LINE_WIDTH: f32 = 1.0;
const COLUMN_OVERSCAN_ROWS: usize = 16;

// 多栏条目几何的唯一实现在 bennu-theme（共享单源）；本文件只保留
// app-ui 私有的图标密度附加字段与虚拟范围换算。常量原样再导出，
// 既有调用点的 `COLUMN_*` 路径保持不变。
pub(crate) use bennu_theme::column_geometry::{
    ColumnEntryGeometry, COLUMN_ENTRY_PADDING, COLUMN_ENTRY_TEXT_SIZE, COLUMN_PADDING,
};

/// 多栏条目几何按当前档位比例缩放；列宽、列间距和面板外层留白固定。
/// 第 i 行顶边恒为 `entries_top_padding + i * entry_scroll_height`。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ColumnGeometry {
    pub(crate) entry_height: f32,
    pub(crate) entry_scroll_height: f32,
    pub(crate) entries_top_padding: f32,
    pub(crate) content_spacing: f32,
    pub(crate) text_size: f32,
    pub(crate) chevron_icon_size: f32,
    pub(crate) entry_spacing: f32,
    pub(crate) entry_padding: iced::Padding,
    pub(crate) icon_density: FileEntryIconDensity,
}

impl ColumnGeometry {
    pub(crate) fn for_level(level: ViewDensityLevel) -> Self {
        // 共享几何按档位 scale 换算；icon_density 是 app-ui 私有附加字段。
        let base = ColumnEntryGeometry::for_scale(level.scale());
        Self {
            entry_height: base.entry_height,
            entry_scroll_height: base.entry_scroll_height,
            entries_top_padding: base.entries_top_padding,
            content_spacing: base.content_spacing,
            text_size: base.text_size,
            chevron_icon_size: base.chevron_icon_size,
            entry_spacing: base.entry_spacing,
            entry_padding: base.entry_padding,
            icon_density: FileEntryIconDensity::Column(level),
        }
    }

    /// 一栏 `item_count` 行的内容总高：上下 padding + 行槽。`virtual_column_content`
    /// 排出来的高度恒等于它，与当前切出哪一段行无关；视口重钉按它算最大偏移，
    /// 与 iced 实际能滚到的底部一致。
    pub(crate) fn content_height(&self, item_count: usize) -> f32 {
        2.0 * f32::from(COLUMN_PADDING[0]) + item_count as f32 * self.entry_scroll_height
    }
}

pub(crate) fn column_initial_rows(window_height: f32, level: ViewDensityLevel) -> usize {
    let geometry = ColumnGeometry::for_level(level);
    crate::virtual_range::initial_rows_for_height(
        window_height - geometry.entries_top_padding,
        geometry.entry_scroll_height,
        COLUMN_OVERSCAN_ROWS,
    )
}
pub(crate) fn column_virtual_range_for_viewport(
    total_rows: usize,
    viewport_offset: f32,
    viewport_height: f32,
    overscan_rows: usize,
    geometry: ColumnGeometry,
) -> VirtualRange {
    let viewport_top = viewport_offset.max(0.0);
    let entry_viewport_top = (viewport_top - geometry.entries_top_padding).max(0.0);
    let entry_viewport_bottom =
        (viewport_top + viewport_height - geometry.entries_top_padding).max(0.0);
    virtual_range_for_viewport(
        total_rows,
        geometry.entry_scroll_height,
        entry_viewport_top,
        entry_viewport_bottom - entry_viewport_top,
        overscan_rows,
    )
}

pub(crate) fn column_browser_view<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    current_directory: &'a Path,
) -> Element<'a, Message> {
    let rendered_directories = column_directories_for_pane(pane);
    let visible_column_count = rendered_directories
        .len()
        .max(browser.user_config().visible_column_count);
    let mut columns = Row::new().spacing(0).height(Length::Fill);

    for index in 0..visible_column_count {
        if let Some(directory) = rendered_directories.get(index) {
            let active_child =
                active_child_for_column(pane, directory, rendered_directories.get(index + 1));
            columns = columns.push(directory_column(
                browser,
                pane,
                index,
                directory,
                active_child.as_deref(),
            ));
        } else {
            columns = columns.push(empty_column(
                pane.id,
                current_directory.to_path_buf(),
                browser.column_width(pane.id, index),
            ));
        }

        if index + 1 < visible_column_count {
            columns = columns.push(column_resize_divider(pane.id, index));
        }
    }
    let real_column_count = rendered_directories.len();
    let scroll_spacer_width = end_scroll_spacer_width(
        real_column_count,
        browser.user_config().visible_column_count,
        browser.pane_content_width_for(pane.id),
        browser.column_width(pane.id, real_column_count.saturating_sub(1)),
    );
    if scroll_spacer_width > f32::EPSILON {
        columns = columns.push(input_blocking_space(
            Length::Fixed(scroll_spacer_width),
            Length::Fill,
        ));
    }
    let scrollbar_region = ScrollbarRegion::ColumnBrowser(pane.id);
    let smooth = smooth_scroll(&scrollbar_region);
    let column_content: Element<'_, Message> = scrollable(smooth.capture(columns))
        .id(column_browser_scroll_id(pane.id))
        .direction(enhanced_horizontal_scrollbar_direction())
        .style(enhanced_scrollbar_style)
        .width(Length::Fill)
        .height(Length::Fill)
        .on_scroll(move |viewport: scrollable::Viewport| {
            let offset = viewport.absolute_offset();
            let bounds = viewport.bounds();
            Message::ColumnBrowserScrolled(pane.id, offset.x, bounds.width)
        })
        .into();
    let column_content = smooth.drive(enhanced_scrollbar(
        column_content,
        ScrollbarAxis::Horizontal,
    ));

    pane_blank_area(
        &pane,
        container(column_content)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(column_browser_style),
    )
}

fn directory_column<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    column_index: usize,
    directory: &Path,
    active_child: Option<&Path>,
) -> Element<'a, Message> {
    let geometry = ColumnGeometry::for_level(browser.user_config().columns_view_density);

    // 占位从操作队列按本栏目录派生,与条目按该目录的排序合入同一条
    // 渲染流后再切虚拟窗口,滚动数学与行渲染共用同一份序列。
    let transfer_placeholders = crate::transfer_placeholders::transfer_placeholders_for_directory(
        &browser.operation_queue,
        directory,
    );
    // 已排的行盖得住视口的偏移范围：没按视口排（加载中、空目录、还没有视口）时每次变化都要知道。
    let mut covered = 0.0..0.0;
    let content = match column_content(pane, directory) {
        ColumnContent::Entries(entries) => {
            let merged_items = crate::transfer_placeholders::merge_entries_with_placeholders(
                entries,
                &transfer_placeholders,
                crate::transfer_placeholder_view::transfer_sort_for_pane_directory(
                    browser, pane, directory,
                ),
            );
            let range = pane
                .column_viewports
                .get(directory)
                .map(|viewport| {
                    column_virtual_range_for_viewport(
                        merged_items.len(),
                        viewport.offset_y,
                        viewport.height,
                        COLUMN_OVERSCAN_ROWS,
                        geometry,
                    )
                })
                .unwrap_or_else(|| {
                    initial_virtual_range(
                        merged_items.len(),
                        geometry.entry_scroll_height,
                        column_initial_rows(
                            browser.main_window_height,
                            browser.user_config().columns_view_density,
                        ),
                    )
                });
            if let Some(viewport) = pane.column_viewports.get(directory) {
                covered = covered_offsets(
                    viewport.offset_y,
                    COLUMN_OVERSCAN_ROWS as f32 * geometry.entry_scroll_height,
                    range.before_height,
                    range.after_height,
                );
            }
            let mut rows = Vec::with_capacity(range.end.saturating_sub(range.start));
            for item_index in range.start..range.end {
                let Some(item) = merged_items.get(item_index) else {
                    break;
                };
                rows.push(match item {
                    crate::transfer_placeholders::MergedTransferItem::Entry {
                        entry,
                        transfer,
                        ..
                    } => column_entry_row(
                        browser,
                        pane,
                        entry,
                        transfer.as_ref(),
                        active_child,
                        selection_run_position_in_merged_items(
                            &merged_items,
                            item_index,
                            pane.selected_paths,
                        ),
                    ),
                    crate::transfer_placeholders::MergedTransferItem::Placeholder(placeholder) => {
                        crate::transfer_placeholder_view::transfer_placeholder_column_row(
                            placeholder,
                            geometry,
                        )
                    }
                });
            }
            virtual_column_content(range, rows, geometry)
        }
        ColumnContent::Pending => Column::new().padding(COLUMN_PADDING).width(Length::Fill),
        ColumnContent::AccessDenied => Column::new()
            .padding(COLUMN_PADDING)
            .width(Length::Fill)
            .push(column_message(tr!("No permission to view this folder")))
            .push(
                container(
                    normal_button(readable_text(tr!("Open as Administrator"))).on_press(
                        Message::AdminFolder(
                            crate::app::admin_folders::AdminFolderMessage::Opened(
                                directory.to_path_buf(),
                            ),
                        ),
                    ),
                )
                .padding(COLUMN_ENTRY_PADDING),
            ),
        ColumnContent::Empty if transfer_placeholders.is_empty() => Column::new()
            .padding(COLUMN_PADDING)
            .width(Length::Fill)
            .push(column_message(empty_location_message(pane.location))),
        ColumnContent::Empty => {
            let merged_items = crate::transfer_placeholders::merge_entries_with_placeholders(
                &[],
                &transfer_placeholders,
                crate::transfer_placeholder_view::transfer_sort_for_pane_directory(
                    browser, pane, directory,
                ),
            );
            let rows: Vec<_> = merged_items
                .iter()
                .filter_map(|item| match item {
                    crate::transfer_placeholders::MergedTransferItem::Placeholder(placeholder) => {
                        Some(
                            crate::transfer_placeholder_view::transfer_placeholder_column_row(
                                placeholder,
                                geometry,
                            ),
                        )
                    }
                    crate::transfer_placeholders::MergedTransferItem::Entry { .. } => None,
                })
                .collect();
            let whole = initial_virtual_range(rows.len(), geometry.entry_scroll_height, rows.len());
            virtual_column_content(whole, rows, geometry)
        }
    };

    let scrollbar_region = ScrollbarRegion::Column {
        pane_id: pane.id,
        directory: directory.to_path_buf(),
    };
    let scroll_directory = directory.to_path_buf();
    let smooth = smooth_scroll(&scrollbar_region);
    let column_scroll = scrollable(smooth.capture(content))
        .id(smooth_scroll_id(&scrollbar_region))
        .direction(enhanced_vertical_scrollbar_direction())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(enhanced_scrollbar_style);
    let column_scroll = report_scroll(
        smooth.drive(enhanced_scrollbar(column_scroll, ScrollbarAxis::Vertical)),
        // 框选跟着每一帧的位置走。
        if browser.selection_marquee.is_some() {
            0.0..0.0
        } else {
            covered
        },
        move |position, motion| {
            Message::ColumnScrolled(
                pane.id,
                scroll_directory.clone(),
                position.offset.y,
                position.bounds.height,
                motion,
            )
        },
    );

    let column = container(column_scroll)
        .width(Length::Fixed(browser.column_width(pane.id, column_index)))
        .height(Length::Fill)
        .style(column_panel_style);

    let directory = directory.to_path_buf();
    track_file_drag_hit_test_marker(
        mouse_area(column)
            .on_enter(Message::DropTargetHovered(pane.id, directory.clone()))
            .on_exit(Message::DropTargetHoverCleared(pane.id, directory.clone()))
            .on_press(Message::ColumnBlankClicked(pane.id, directory.clone()))
            .on_release(Message::DropTargetReleased(pane.id, directory.clone()))
            .on_right_press(Message::ColumnBlankRightClicked(pane.id, directory.clone())),
        FileDragHitTestMarker::DirectoryTarget {
            pane_id: pane.id,
            directory,
        },
    )
}

fn empty_column(
    pane_id: BrowserPaneId,
    fallback_directory: PathBuf,
    width: f32,
) -> Element<'static, Message> {
    track_file_drag_hit_test_marker(
        mouse_area(
            container(Space::new().height(Length::Fill))
                .width(Length::Fixed(width))
                .height(Length::Fill)
                .style(column_panel_style),
        )
        .on_press(Message::ColumnPlaceholderPressed(pane_id))
        .on_release(Message::DropTargetReleased(
            pane_id,
            fallback_directory.clone(),
        ))
        .on_right_press(Message::BlankAreaRightClicked(
            pane_id,
            fallback_directory.clone(),
        )),
        FileDragHitTestMarker::DirectoryTarget {
            pane_id,
            directory: fallback_directory,
        },
    )
}

/// 最后一栏后面垫的空白：栏多过一页时最后一栏还能接着往左滚，最多滚到它贴着左边（宽 = 窗格宽 −
/// 最后一栏宽），再往后没有了，怎么滚屏上都留着最后一栏。栏不够一页时空栏已经补满一页，不垫。
fn end_scroll_spacer_width(
    real_column_count: usize,
    visible_column_count: usize,
    viewport_width: f32,
    last_column_width: f32,
) -> f32 {
    if real_column_count < visible_column_count {
        return 0.0;
    }
    (viewport_width - last_column_width).max(0.0)
}

fn column_resize_divider(pane_id: BrowserPaneId, column_index: usize) -> Element<'static, Message> {
    let visible_line = container(Space::new().width(Length::Fixed(COLUMN_RESIZE_LINE_WIDTH)))
        .width(Length::Fixed(COLUMN_RESIZE_LINE_WIDTH))
        .height(Length::Fill)
        .style(column_resize_divider_style);
    let divider = row![
        Space::new().width(Length::Fill),
        visible_line,
        Space::new().width(Length::Fill),
    ]
    .width(Length::Fixed(COLUMN_RESIZE_DIVIDER_WIDTH))
    .height(Length::Fill);

    mouse_area(divider)
        .on_press(Message::ColumnResizeStarted(pane_id, column_index))
        .on_release(Message::DragSelectionFinished)
        .interaction(iced::mouse::Interaction::ResizingHorizontally)
        .into()
}

fn column_message(message: String) -> Element<'static, Message> {
    // 空目录提示属于面板 chrome，保持基础字号，不随密度档位缩放。
    container(readable_text(message).size(COLUMN_ENTRY_TEXT_SIZE))
        .padding(COLUMN_ENTRY_PADDING)
        .width(Length::Fill)
        .into()
}

/// 栏内容：上下 padding + 前 spacer + 行槽 + 后 spacer，不用 `Column::spacing`。
/// 行间隙放在每个行槽的底部：iced 的 `Column::push` 会丢掉高为 0 的子元素，
/// 若由 spacing 承担间隙，spacer 归零被丢时会连带少一格间隙，整栏高度随虚拟
/// 窗口位置跳动，滚到底时又与视口重钉的估算对不上，画面在底部来回弹。
/// 这样排出来的高度恒为 `ColumnGeometry::content_height(总行数)`。
fn virtual_column_content<'a, Message: 'a, Renderer: iced::advanced::Renderer + 'a>(
    range: VirtualRange,
    rows: impl IntoIterator<Item = Element<'a, Message, iced::Theme, Renderer>>,
    geometry: ColumnGeometry,
) -> Column<'a, Message, iced::Theme, Renderer> {
    let slot_gap = iced::Padding {
        bottom: geometry.content_spacing,
        ..iced::Padding::ZERO
    };
    // 行按在整栏里的序号对应控件状态：窗口挪动时留下的行不重排文字（见 `keyed_rows`）。
    let rows = (range.start as u64..).zip(
        rows.into_iter()
            .map(|row| container(row).width(Length::Fill).padding(slot_gap).into()),
    );
    Column::new()
        .padding(COLUMN_PADDING)
        .width(Length::Fill)
        .push(Space::new().height(Length::Fixed(range.before_height.max(0.0))))
        .push(keyed_rows(rows))
        .push(Space::new().height(Length::Fixed(range.after_height.max(0.0))))
}

fn column_entry_row<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    entry: &DirectoryEntry,
    transfer: Option<&crate::transfer_placeholders::TransferPlaceholder>,
    active_child: Option<&Path>,
    selection_run_position: Option<SelectionRunPosition>,
) -> Element<'a, Message> {
    let geometry = ColumnGeometry::for_level(browser.user_config().columns_view_density);
    let visual_state = FileEntryVisualState::from_entry_context(
        pane,
        entry.path(),
        active_child == Some(entry.path()),
    );
    let modifier = browser.file_entry_content_modifier(entry.path());
    let icon_tone = visual_state.icon_tone();

    let name: Element<'a, Message> = if pane.renaming == Some(entry.path()) {
        // 行槽高固定 24px（基准档），不显式压缩输入框时 iced 默认字号 16
        // 加默认 padding 5 会撑到 ~31px 溢出行槽，边框盖住文字。
        rename_field(
            inline_text_field(&tr!("File name"), pane.rename_input)
                .id(rename_input_id())
                .on_input(Message::RenameInputChanged)
                .on_submit(Message::RenameSelected)
                .style(entry_text_input_style(modifier))
                .padding([2, 4])
                .size(geometry.text_size as u32)
                .width(Length::Fill),
            pane.rename_hint,
            browser.active_language(),
        )
    } else {
        let name = entry.name().to_string_lossy().into_owned();
        container(measured_middle_ellipsized_text_with_hint(
            name.clone(),
            geometry.text_size,
            full_name_bubble(name),
        ))
        .style(visual_state.content_style(modifier))
        .into()
    };

    // 行里已有条目：按路径回查在大目录里是线性的，越往下滚每帧越慢。
    let acts_as_directory = entry.expands_as_directory();
    let trailing: Element<'static, Message> = if acts_as_directory {
        themed_icon(
            IconSymbol::ChevronRight,
            icon_tone,
            geometry.chevron_icon_size,
        )
        .into()
    } else {
        Space::new()
            .width(Length::Fixed(geometry.chevron_icon_size))
            .into()
    };

    let row_content = row![
        crate::transfer_placeholder_view::entry_icon_with_transfer(
            entry_thumbnail_or_icon(browser, entry, icon_tone, geometry.icon_density),
            transfer,
            geometry.icon_density.thumbnail_size(),
        ),
        name,
        trailing
    ]
    .spacing(geometry.entry_spacing)
    .align_y(Alignment::Center);
    let row_container = container(row_content)
        .padding(geometry.entry_padding)
        .height(Length::Fixed(geometry.entry_height))
        .center_y(Length::Fixed(geometry.entry_height))
        .width(Length::Fill);
    let row_container = match visual_state.row_style_for_selection_run(selection_run_position) {
        Some(style) => row_container.style(style),
        None => row_container,
    };

    let row_area = mouse_area(row_container)
        .on_enter(Message::EntryHovered(pane.id, entry.path().to_path_buf()))
        .on_exit(Message::EntryHoverCleared(
            pane.id,
            entry.path().to_path_buf(),
        ))
        .on_press(Message::ColumnEntryClicked(
            pane.id,
            entry.path().to_path_buf(),
        ))
        .on_release(Message::EntryReleased(pane.id, entry.path().to_path_buf()))
        .on_right_press(Message::EntryRightClicked(
            pane.id,
            entry.path().to_path_buf(),
        ))
        .interaction(iced::mouse::Interaction::Pointer);

    let row_area = if acts_as_directory {
        row_area.on_middle_press(crate::model::entry_middle_press_message(pane.id, entry))
    } else {
        row_area
    };

    let row_element: Element<'a, Message> = row_area.into();
    track_column_entry_bounds(row_element, pane.id, entry.path().to_path_buf())
}

/// 选中连排位置:邻居只在合并流中相邻真实条目同被选中时延续连排,
/// 占位与空槽天然断开。
fn selection_run_position_in_merged_items(
    merged_items: &[crate::transfer_placeholders::MergedTransferItem],
    index: usize,
    selected_paths: &std::collections::HashSet<PathBuf>,
) -> Option<SelectionRunPosition> {
    let item = merged_items.get(index)?;
    let entry = match item {
        crate::transfer_placeholders::MergedTransferItem::Entry { entry, .. } => *entry,
        crate::transfer_placeholders::MergedTransferItem::Placeholder(_) => return None,
    };
    if !selected_paths.contains(entry.path()) {
        return None;
    }
    let neighbor_selected = |offset: usize| {
        merged_items
            .get(offset)
            .is_some_and(|neighbor| match neighbor {
                crate::transfer_placeholders::MergedTransferItem::Entry {
                    entry: neighbor_entry,
                    ..
                } => selected_paths.contains(neighbor_entry.path()),
                crate::transfer_placeholders::MergedTransferItem::Placeholder(_) => false,
            })
    };
    Some(SelectionRunPosition::from_neighbors(
        index.checked_sub(1).is_some_and(neighbor_selected),
        neighbor_selected(index + 1),
    ))
}

/// 多栏各栏的排序配置:当前目录用扫描选项,其余栏用各自展开目录的排序。
fn column_content<'a>(pane: BrowserPaneView<'a>, directory: &Path) -> ColumnContent<'a> {
    if pane.current_directory() == Some(directory) {
        return match pane.current_directory_content() {
            DirectoryContentAvailability::Pending => ColumnContent::Pending,
            DirectoryContentAvailability::Available([]) => ColumnContent::Empty,
            DirectoryContentAvailability::Available(entries) => ColumnContent::Entries(entries),
        };
    }

    match pane.expanded_directories.get(directory) {
        Some(expanded) => match &expanded.status {
            ExpandedDirectoryStatus::Loading if expanded.entries.is_empty() => {
                ColumnContent::Pending
            }
            ExpandedDirectoryStatus::Loading => ColumnContent::Entries(&expanded.entries),
            ExpandedDirectoryStatus::Loaded | ExpandedDirectoryStatus::Refreshing
                if expanded.entries.is_empty() =>
            {
                ColumnContent::Empty
            }
            ExpandedDirectoryStatus::Loaded | ExpandedDirectoryStatus::Refreshing => {
                ColumnContent::Entries(&expanded.entries)
            }
            ExpandedDirectoryStatus::Error => ColumnContent::Empty,
            ExpandedDirectoryStatus::AccessDenied => ColumnContent::AccessDenied,
        },
        None => ColumnContent::Pending,
    }
}

pub(crate) fn column_directories(browser: &FileBrowser) -> Vec<PathBuf> {
    let Some(pane) = browser.pane_view(browser.active_pane_id()) else {
        return Vec::new();
    };
    column_directories_for_pane(pane)
}

/// 分栏显示的目录链；不是目录的位置没有。
pub(crate) fn column_directories_for_pane(pane: BrowserPaneView<'_>) -> Vec<PathBuf> {
    let Some(current_directory) = pane.current_directory() else {
        return Vec::new();
    };

    if let Some(directories) = pane
        .file_drag
        .and_then(|drag| drag.source_column_directories(pane.id, pane.active_tab_id))
    {
        return directories.to_vec();
    }
    let mut directories = vec![current_directory.to_path_buf()];
    if let Some(open_directory) = pane.deepest_open_column_directory {
        append_column_directory_chain(&mut directories, current_directory, open_directory);
    }
    directories
}

/// 从 current_dir 向 deepest 逐级展开祖先链;拖拽扩链(spring_open)
/// 复用同一规则,保证快照写回与渲染链一致。
pub(crate) fn append_column_directory_chain(
    directories: &mut Vec<PathBuf>,
    current_dir: &Path,
    selected_directory: &Path,
) {
    if selected_directory == current_dir || !selected_directory.starts_with(current_dir) {
        return;
    }

    let mut ancestors = Vec::new();
    let mut cursor = Some(selected_directory);
    while let Some(path) = cursor {
        if path == current_dir {
            break;
        }
        if !path.starts_with(current_dir) {
            break;
        }
        ancestors.push(path.to_path_buf());
        cursor = path.parent();
    }
    ancestors.reverse();
    directories.extend(ancestors);
}

fn active_child_for_column(
    pane: BrowserPaneView<'_>,
    directory: &Path,
    next_directory: Option<&PathBuf>,
) -> Option<PathBuf> {
    if let Some(next_directory) = next_directory {
        return Some(next_directory.clone());
    }

    let selected = pane.selected?;
    if selected.parent() == Some(directory) {
        return Some(selected.to_path_buf());
    }
    None
}

enum ColumnContent<'a> {
    Pending,
    Empty,
    /// 当前用户进不去这一栏的文件夹：栏里说明，给「以管理员身份打开」。
    AccessDenied,
    Entries(&'a [DirectoryEntry]),
}

#[cfg(test)]
#[path = "three_column_view/directory_content_tests.rs"]
mod directory_content_tests;

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;
    use crate::model::BrowserLocation;
    // 回归锚点引用的共享基准常量（生产代码已不再直接使用）。
    use bennu_theme::column_geometry::{
        COLUMN_CONTENT_SPACING, COLUMN_ENTRY_HEIGHT, COLUMN_ENTRY_SPACING,
    };

    fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
        DirectoryEntry::new(
            path,
            kind,
            EntryMetadata {
                len: 0,
                modified: None,
                ..EntryMetadata::default()
            },
            false,
            false,
            false,
        )
    }

    fn loaded_expanded_directory(entries: Vec<DirectoryEntry>) -> crate::model::ExpandedDirectory {
        crate::model::ExpandedDirectory {
            entries: entries.into(),
            directory_discovery: None,
            status: ExpandedDirectoryStatus::Loaded,
            is_expanded: true,
            is_collapsing: false,
            animation_progress: 1.0,
            load_generation: 0,
            load_context: None,
            load_cancel: None,
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        }
    }

    fn test_pane_view<'a>(
        location: &'a BrowserLocation,
        entries: &'a crate::model::DirectoryEntrySnapshot,
        selected: Option<&'a PathBuf>,
        selected_paths: &'a HashSet<PathBuf>,
        deepest_open_column_directory: Option<&'a PathBuf>,
        expanded_directories: &'a HashMap<PathBuf, crate::model::ExpandedDirectory>,
        column_viewports: &'a HashMap<PathBuf, crate::thumbnail_cache::ColumnViewport>,
    ) -> BrowserPaneView<'a> {
        BrowserPaneView {
            id: BrowserPaneId::PRIMARY,
            location,
            entries,
            directory_discovery: None,
            directory_loading_placeholder: None,
            selected,
            selected_paths,
            deepest_open_column_directory,
            hovered_entry: None,
            expanded_directories,
            column_viewports,
            list_viewport: None,
            // 这些测试不排列表行流、图标格子，借一份不回收的空缓存就够。
            list_rows: Box::leak(Box::default()),
            icon_cells: Box::leak(Box::default()),
            icon_grid_viewport: crate::model::IconGridViewport::default(),
            view_mode: crate::model::BrowserViewMode::Columns,
            chosen_view_mode: crate::model::BrowserViewMode::Columns,
            tabs: &[],
            active_tab_id: 0,
            tab_animations: None,
            address_editing: None,
            address_transition_fraction: 0.0,
            address_exit_snapshot: None,
            directory_collection_phase: crate::model::DirectoryCollectionPhase::Ready,
            read_failure: None,
            renaming: None,
            rename_input: "",
            rename_hint: None,
            file_drag: None,
            tab_bar_reveal_fraction: 0.0,
        }
    }

    #[test]
    fn column_virtual_range_starts_rows_after_the_top_padding() {
        let geometry = ColumnGeometry::for_level(crate::config::ViewDensityLevel::DEFAULT);
        // 回归锚点：第 0 行紧贴上 padding，间隙在每个行槽底部。
        assert_eq!(geometry.entries_top_padding, 5.0);

        let first = column_virtual_range_for_viewport(
            10,
            geometry.entries_top_padding,
            geometry.entry_height,
            0,
            geometry,
        );
        assert_eq!((first.start, first.end), (0, 1));

        let second = column_virtual_range_for_viewport(
            10,
            geometry.entries_top_padding + geometry.entry_scroll_height,
            geometry.entry_height,
            0,
            geometry,
        );
        assert_eq!((second.start, second.end), (1, 2));
    }

    #[test]
    fn column_initial_rows_cover_full_window_without_scroll() {
        // 回归：34 条目目录在内容不溢出列高、永远不会产生滚动事件时，
        // 初始窗口也必须完整覆盖最后一行。
        let default_level = crate::config::ViewDensityLevel::DEFAULT;
        let geometry = ColumnGeometry::for_level(default_level);
        let range = initial_virtual_range(
            34,
            geometry.entry_scroll_height,
            column_initial_rows(900.0, default_level),
        );
        assert_eq!(range.end, 34);
        assert_eq!(range.after_height, 0.0);

        let rows = column_initial_rows(900.0, default_level);
        assert!(rows as f32 * geometry.entry_scroll_height >= 900.0 - geometry.entries_top_padding);
    }

    #[test]
    fn column_geometry_scales_entry_dimensions_and_keeps_column_width_chrome() {
        let default_geometry = ColumnGeometry::for_level(crate::config::ViewDensityLevel::DEFAULT);
        assert_eq!(default_geometry.entry_height, COLUMN_ENTRY_HEIGHT);
        assert_eq!(
            default_geometry.entry_scroll_height,
            COLUMN_ENTRY_HEIGHT + COLUMN_CONTENT_SPACING as f32
        );
        assert_eq!(
            default_geometry.entries_top_padding,
            COLUMN_PADDING[0] as f32
        );
        assert_eq!(
            default_geometry.content_spacing,
            COLUMN_CONTENT_SPACING as f32
        );
        assert_eq!(default_geometry.text_size, COLUMN_ENTRY_TEXT_SIZE);
        assert_eq!(
            default_geometry.chevron_icon_size,
            bennu_theme::column_geometry::COLUMN_CHEVRON_ICON_SIZE
        );
        assert_eq!(default_geometry.entry_spacing, COLUMN_ENTRY_SPACING as f32);

        let level = crate::config::ViewDensityLevel::from_index(6);
        let scale = level.scale();
        let geometry = ColumnGeometry::for_level(level);
        // 缩放尺寸按设计四舍五入到整数像素。
        assert_eq!(geometry.entry_height, (COLUMN_ENTRY_HEIGHT * scale).round());
        assert_eq!(
            geometry.content_spacing,
            (COLUMN_CONTENT_SPACING as f32 * scale).round()
        );
        // 面板 padding 固定不缩放。
        assert_eq!(geometry.entries_top_padding, COLUMN_PADDING[0] as f32);
        assert_eq!(geometry.text_size, (COLUMN_ENTRY_TEXT_SIZE * scale).round());
        assert_eq!(
            geometry.entry_padding.right,
            (COLUMN_ENTRY_PADDING[1] as f32 * scale).round()
        );
    }

    #[test]
    fn open_column_context_opens_child_column() {
        let current_dir = PathBuf::from("/workspace");
        let directory = current_dir.join("alpha");
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![test_entry(
            directory.clone(),
            FileKind::Directory,
        )]);
        let selected_paths = HashSet::from([directory.clone()]);
        let expanded_directories = HashMap::new();
        let column_viewports = HashMap::new();
        let location = BrowserLocation::Directory(current_dir.clone());
        let pane = test_pane_view(
            &location,
            &entries,
            Some(&directory),
            &selected_paths,
            Some(&directory),
            &expanded_directories,
            &column_viewports,
        );

        assert_eq!(
            column_directories_for_pane(pane),
            vec![current_dir, directory]
        );
    }

    #[test]
    fn selected_directory_without_open_column_context_does_not_open_child_column() {
        let current_dir = PathBuf::from("/workspace");
        let directory = current_dir.join("alpha");
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![test_entry(
            directory.clone(),
            FileKind::Directory,
        )]);
        let selected_paths = HashSet::from([directory.clone()]);
        let expanded_directories = HashMap::new();
        let column_viewports = HashMap::new();
        let location = BrowserLocation::Directory(current_dir.clone());
        let pane = test_pane_view(
            &location,
            &entries,
            Some(&directory),
            &selected_paths,
            None,
            &expanded_directories,
            &column_viewports,
        );

        assert_eq!(column_directories_for_pane(pane), vec![current_dir]);
    }

    #[test]
    fn multiple_selected_directories_do_not_open_child_column() {
        let current_dir = PathBuf::from("/workspace");
        let first = current_dir.join("alpha");
        let second = current_dir.join("beta");
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![
            test_entry(first.clone(), FileKind::Directory),
            test_entry(second.clone(), FileKind::Directory),
        ]);
        let selected_paths = HashSet::from([first, second.clone()]);
        let expanded_directories = HashMap::new();
        let column_viewports = HashMap::new();
        let location = BrowserLocation::Directory(current_dir.clone());
        let pane = test_pane_view(
            &location,
            &entries,
            Some(&second),
            &selected_paths,
            None,
            &expanded_directories,
            &column_viewports,
        );

        assert_eq!(column_directories_for_pane(pane), vec![current_dir]);
    }

    #[test]
    fn multi_selection_preserves_open_child_column() {
        let current_dir = PathBuf::from("/workspace");
        let open_directory = current_dir.join("project");
        let selected_file = current_dir.join("notes.txt");
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![
            test_entry(open_directory.clone(), FileKind::Directory),
            test_entry(selected_file.clone(), FileKind::File),
        ]);
        let selected_paths = HashSet::from([open_directory.clone(), selected_file.clone()]);
        let expanded_directories = HashMap::from([(
            open_directory.clone(),
            loaded_expanded_directory(Vec::new()),
        )]);
        let column_viewports = HashMap::new();
        let location = BrowserLocation::Directory(current_dir.clone());
        let pane = test_pane_view(
            &location,
            &entries,
            Some(&selected_file),
            &selected_paths,
            Some(&open_directory),
            &expanded_directories,
            &column_viewports,
        );

        assert_eq!(
            column_directories_for_pane(pane),
            vec![current_dir, open_directory]
        );
    }

    /// 滚到最右时最后一栏正好贴着左边：内容宽减去视口宽 = 最后一栏左边的位置。栏宽、窗格宽
    /// 怎么变都成立（分屏、拖宽过的栏），最后一栏比窗格还宽时不垫。
    #[test]
    fn scrolling_to_the_end_leaves_the_last_column_at_the_left_edge() {
        let divider = COLUMN_RESIZE_DIVIDER_WIDTH;
        for (real, visible, column_width, viewport_width) in [
            (4, 4, 200.0, 815.0),
            (7, 4, 200.0, 815.0),
            (6, 3, 420.0, 600.0),
            (5, 5, 96.0, 400.0),
        ] {
            let spacer = end_scroll_spacer_width(real, visible, viewport_width, column_width);
            let content_width = real as f32 * column_width + (real - 1) as f32 * divider + spacer;
            let last_column_left = (real - 1) as f32 * (column_width + divider);
            assert!(
                (content_width - viewport_width - last_column_left).abs() < 0.01,
                "{real} columns of {column_width} in {viewport_width}"
            );
        }
        assert_eq!(end_scroll_spacer_width(3, 4, 815.0, 200.0), 0.0);
        assert_eq!(end_scroll_spacer_width(5, 4, 300.0, 400.0), 0.0);
    }

    #[test]
    fn a_location_that_is_not_a_directory_has_no_column_chain() {
        let entries = crate::model::DirectoryEntrySnapshot::from(vec![test_entry(
            PathBuf::from("/origin/report.txt"),
            FileKind::File,
        )]);
        let selected_paths = HashSet::new();
        let expanded_directories = HashMap::new();
        let column_viewports = HashMap::new();
        let pane = test_pane_view(
            &BrowserLocation::Trash,
            &entries,
            None,
            &selected_paths,
            None,
            &expanded_directories,
            &column_viewports,
        );

        assert!(column_directories_for_pane(pane).is_empty());
    }
}
