use std::path::{Path, PathBuf};

use iced::widget::{button, container, mouse_area, opaque, responsive, scrollable, stack, Column};
use iced::{mouse, Element, Length};

use bennu_theme::address_bar::{
    address_bar_overlay, AddressBarMetrics, BreadcrumbMeasurement, ElasticBreadcrumbs,
};
use bennu_theme::styles::fade_text_input;

use super::input_look::InputLook;

use crate::app::panes::BrowserPaneView;
use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::app::FileBrowser;
use crate::appearance::{
    faded_button_style, path_suggestion_item_style, path_suggestions_style, scale_color_alpha,
    selected_path_suggestion_item_style,
};
use crate::breadcrumb_drop_target_bounds::{
    track_breadcrumb_drop_target, track_breadcrumb_viewport,
};
use crate::formatting::format_middle_ellipsized_text;
use crate::model::{
    breadcrumb_segments, displayed_address_directory, BreadcrumbSegment, BreadcrumbSegmentKind,
    BrowserLocation, BrowserPaneId, FileDropTarget, Message, ScrollbarRegion, SearchDirectoryScope,
    SearchWorkspaceState,
};
use crate::view::{icon_tone_style, themed_icon, IconTone};
use bennu_preview::panel_text::readable_text;
use bennu_theme::anchored_popup::anchored_popup;
use bennu_theme::icons::IconSymbol;
use bennu_theme::measured_text::measured_middle_ellipsized_line;

const PATH_SUGGESTION_MAX_CHARS: usize = 72;

pub(crate) fn address_input_id(pane_id: BrowserPaneId) -> iced::widget::Id {
    iced::widget::Id::from(format!("address-input-{}", pane_id.key()))
}

/// `look` 跟着它所在的那条栏：顶部标准，底部条里紧凑。
pub(crate) fn address_bar<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    look: InputLook,
) -> Element<'a, Message> {
    let metrics = look.metrics;
    let address_bar_directory = match pane.location {
        BrowserLocation::Directory(current_directory) => displayed_address_directory(
            current_directory,
            pane.view_mode,
            pane.deepest_open_column_directory,
        ),
        BrowserLocation::Trash => return trash_address_bar(pane.id, look),
        BrowserLocation::Network(place) => return network_address_bar(pane.id, place, look),
        BrowserLocation::Administrator(directory) => {
            return administrator_address_bar(pane.id, directory, look)
        }
        BrowserLocation::Search(search) => return search_address_bar(browser, pane, search, look),
    };

    let editing_fraction = pane.address_transition_fraction.clamp(0.0, 1.0);
    let breadcrumb_fraction = 1.0 - editing_fraction;
    let breadcrumbs = breadcrumb_layer(
        browser,
        pane,
        address_bar_directory,
        breadcrumb_fraction,
        pane.address_editing.is_none(),
        metrics,
    );

    let anchor: Element<'a, Message> = if let Some(session) = pane.address_editing {
        let field = look.field;
        let input = look
            .text_field(&tr!("Path"), &session.draft)
            .id(address_input_id(pane.id))
            .on_input(move |value| Message::AddressDraftChanged(pane.id, value))
            .on_submit(Message::AddressEditingSubmitted(pane.id))
            .style(move |theme, status| fade_text_input(field(theme, status), editing_fraction))
            .width(Length::Fill);

        stack([breadcrumbs, opaque(address_bar_overlay(input))])
            .width(Length::Fill)
            .height(Length::Fixed(metrics.height))
            .into()
    } else if let Some(snapshot) = pane.address_exit_snapshot {
        let snapshot = address_bar_overlay(address_exit_snapshot(snapshot, editing_fraction, look));
        stack([breadcrumbs, snapshot])
            .width(Length::Fill)
            .height(Length::Fixed(metrics.height))
            .into()
    } else {
        breadcrumbs
    };

    let popup = pane.address_editing.and_then(|session| {
        (!session.suggestions.is_empty()).then(|| path_suggestions_panel(pane.id, session))
    });

    address_bar_surface(anchored_popup(anchor, popup), pane.id, look)
}

/// 搜索结果：搜索图标 + 搜的文件夹路径（点任一层退出搜索去那里）；搜所有已索引位置时
/// 只显示文字。
fn search_address_bar<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    search: &'a SearchWorkspaceState,
    look: InputLook,
) -> Element<'a, Message> {
    let metrics = look.metrics;
    let icon = container(themed_icon(
        IconSymbol::Search,
        IconTone::Normal,
        metrics.icon_size,
    ))
    .padding(iced::padding::left(metrics.field_padding_x));
    let place: Element<'a, Message> =
        if search.root.selected_scope() == SearchDirectoryScope::AllIndexedLocations {
            container(bar_text(tr!("All indexed locations"), metrics))
                .padding([metrics.padding_y, 8.0])
                .width(Length::Fill)
                .into()
        } else {
            breadcrumb_layer(browser, pane, search.root.path(), 1.0, true, metrics)
        };
    address_bar_surface(
        iced::widget::row![icon, place]
            .align_y(iced::Alignment::Center)
            .width(Length::Fill)
            .into(),
        pane.id,
        look,
    )
}

fn trash_address_bar<'a>(pane_id: BrowserPaneId, look: InputLook) -> Element<'a, Message> {
    let metrics = look.metrics;
    let content = container(
        iced::widget::row![
            themed_icon(IconSymbol::Trash, IconTone::Normal, metrics.icon_size),
            bar_text(tr!("Trash"), metrics),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
    )
    .padding([metrics.padding_y, metrics.field_padding_x])
    .width(Length::Fill)
    .height(Length::Fixed(metrics.height));

    address_bar_surface(content.into(), pane_id, look)
}

/// 「局域网 › 电脑」：点「局域网」回到整个局域网。
fn network_address_bar<'a>(
    pane_id: BrowserPaneId,
    place: &desktop_linux::NetworkNeighborhood,
    look: InputLook,
) -> Element<'a, Message> {
    let metrics = look.metrics;
    use crate::app::network_neighborhood::{neighborhood_label, NetworkNeighborhoodMessage};
    let whole_network = desktop_linux::NetworkNeighborhood::whole_network();
    let mut crumbs = iced::widget::row![button(
        iced::widget::row![
            themed_icon(IconSymbol::Network, IconTone::Normal, metrics.icon_size),
            bar_text(neighborhood_label(&whole_network), metrics),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
    )
    .padding([metrics.padding_y, metrics.horizontal_padding])
    .height(Length::Fixed(metrics.height))
    .style(|theme, status| faded_button_style(theme, status, 1.0, false))
    .on_press_maybe((*place != whole_network).then(|| {
        Message::NetworkNeighborhood(NetworkNeighborhoodMessage::Shown(whole_network.clone()))
    }))]
    .align_y(iced::Alignment::Center);
    if place.host().is_some() {
        crumbs = crumbs
            .push(themed_icon(
                IconSymbol::ChevronRight,
                IconTone::Normal,
                metrics.separator_size,
            ))
            .push(
                container(bar_text(neighborhood_label(place), metrics))
                    .padding([metrics.padding_y, metrics.horizontal_padding]),
            );
    }
    address_bar_surface(
        container(crumbs)
            .width(Length::Fill)
            .height(Length::Fixed(metrics.height))
            .into(),
        pane_id,
        look,
    )
}

/// 「管理员 › / › root › …」：点哪一级就以管理员身份去哪一级。
fn administrator_address_bar<'a>(
    pane_id: BrowserPaneId,
    directory: &Path,
    look: InputLook,
) -> Element<'a, Message> {
    use crate::app::admin_folders::AdminFolderMessage;
    let metrics = look.metrics;
    let mut crumbs = iced::widget::row![container(
        iced::widget::row![
            themed_icon(IconSymbol::Lock, IconTone::Warning, metrics.icon_size),
            bar_text(tr!("Administrator"), metrics),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
    )
    .padding([metrics.padding_y, metrics.horizontal_padding])]
    .align_y(iced::Alignment::Center);
    let mut levels = directory.ancestors().collect::<Vec<_>>();
    levels.reverse();
    for level in levels {
        let name = level.file_name().map_or_else(
            || "/".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        crumbs =
            crumbs
                .push(themed_icon(
                    IconSymbol::ChevronRight,
                    IconTone::Normal,
                    metrics.separator_size,
                ))
                .push(
                    button(measured_middle_ellipsized_line(
                        name,
                        metrics.text_size,
                        metrics.line_height,
                    ))
                    .padding([metrics.padding_y, metrics.horizontal_padding])
                    .height(Length::Fixed(metrics.height))
                    .style(|theme, status| faded_button_style(theme, status, 1.0, false))
                    .on_press_maybe((level != directory).then(|| {
                        Message::AdminFolder(AdminFolderMessage::Opened(level.to_path_buf()))
                    })),
                );
    }
    address_bar_surface(
        container(crumbs)
            .width(Length::Fill)
            .height(Length::Fixed(metrics.height))
            .clip(true)
            .into(),
        pane_id,
        look,
    )
}

fn address_bar_surface<'a>(
    content: Element<'a, Message>,
    pane_id: BrowserPaneId,
    look: InputLook,
) -> Element<'a, Message> {
    mouse_area(
        container(content)
            .width(Length::Fill)
            .height(Length::Fixed(look.metrics.height))
            .style(look.frame),
    )
    .on_press(Message::AddressEditingRequested(pane_id))
    .interaction(mouse::Interaction::Text)
    .into()
}

fn breadcrumb_layer<'a>(
    browser: &'a FileBrowser,
    pane: BrowserPaneView<'a>,
    address_bar_directory: &Path,
    opacity: f32,
    registers_drop_targets: bool,
    metrics: AddressBarMetrics,
) -> Element<'a, Message> {
    let pane_id = pane.id;
    let segments = breadcrumb_segments(address_bar_directory, &browser.home_dir);
    // 设了样式的文件夹在路径栏里前面带一个小文件夹图标（颜色、小图标）。
    let styles: Vec<Option<file_core::FolderStyle>> = segments
        .iter()
        .map(|segment| browser.folder_styles.get(&segment.target).cloned())
        .collect();
    let active_drop_target = browser.file_drop_session.as_ref().and_then(|session| {
        match session.hovered_target.as_ref() {
            Some(FileDropTarget::Directory(directory)) => Some(directory.clone()),
            Some(
                FileDropTarget::AdministratorDirectory(_)
                | FileDropTarget::Trash
                | FileDropTarget::LocalSend
                | FileDropTarget::LocalSendDevice(_)
                | FileDropTarget::SidebarBookmarkSlot(_)
                | FileDropTarget::Tab(_)
                | FileDropTarget::Terminal(_)
                | FileDropTarget::ToolbarButton(_),
            )
            | None => None,
        }
    });
    responsive(move |viewport_size| {
        breadcrumb_scrollable(
            pane_id,
            segments.clone(),
            styles.clone(),
            opacity,
            viewport_size.width,
            active_drop_target.clone(),
            registers_drop_targets,
            metrics,
        )
    })
    .width(Length::Fill)
    .height(Length::Fixed(metrics.height))
    .into()
}

fn breadcrumb_scrollable<'a>(
    pane_id: BrowserPaneId,
    segments: Vec<BreadcrumbSegment>,
    styles: Vec<Option<file_core::FolderStyle>>,
    opacity: f32,
    viewport_width: f32,
    active_drop_target: Option<PathBuf>,
    registers_drop_targets: bool,
    metrics: AddressBarMetrics,
) -> Element<'a, Message> {
    let region = ScrollbarRegion::AddressBar(pane_id);
    let breadcrumbs = elastic_breadcrumbs(
        pane_id,
        segments,
        styles,
        opacity,
        viewport_width,
        active_drop_target,
        registers_drop_targets,
        metrics,
    );
    let smooth = smooth_scroll(&region);
    let scroller = scrollable(smooth.capture(breadcrumbs))
        .id(smooth_scroll_id(&region))
        // 面包屑不画滚动条：路径下面多一根线只是噪音，滚轮照样横向滚动。
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::hidden(),
        ))
        .width(Length::Fill)
        .height(Length::Fixed(metrics.height))
        .on_scroll(|_| Message::AddressBarScrolled);
    smooth.drive(if registers_drop_targets {
        track_breadcrumb_viewport(scroller, pane_id)
    } else {
        scroller.into()
    })
}

fn elastic_breadcrumbs<'a>(
    pane_id: BrowserPaneId,
    segments: Vec<BreadcrumbSegment>,
    styles: Vec<Option<file_core::FolderStyle>>,
    opacity: f32,
    viewport_width: f32,
    active_drop_target: Option<PathBuf>,
    registers_drop_targets: bool,
    metrics: AddressBarMetrics,
) -> Element<'a, Message> {
    let mut children = Vec::with_capacity(segments.len().saturating_mul(2).saturating_sub(1));
    let mut measurements = Vec::with_capacity(segments.len());

    for (index, (segment, style)) in segments.into_iter().zip(styles).enumerate() {
        if index > 0 {
            children.push(faded_icon(
                IconSymbol::ChevronRight,
                metrics.separator_size,
                opacity,
            ));
        }

        let display_text = segment.display_text();
        let content: Element<'a, Message> = match segment.kind {
            BreadcrumbSegmentKind::Home => {
                faded_icon(IconSymbol::House, metrics.icon_size, opacity)
            }
            BreadcrumbSegmentKind::Root | BreadcrumbSegmentKind::Name(_) => {
                let name = measured_middle_ellipsized_line(
                    display_text.clone(),
                    metrics.text_size,
                    metrics.line_height,
                );
                match &style {
                    Some(style) => iced::widget::row![
                        bennu_preview::folder_looks::styled_folder_icon(
                            style,
                            crate::file_entry_view::icon_tone_style(
                                crate::file_entry_view::FileEntryIconTone::Normal,
                            ),
                            metrics.icon_size,
                            opacity,
                        ),
                        name
                    ]
                    .spacing(4)
                    .align_y(iced::Alignment::Center)
                    .into(),
                    None => name,
                }
            }
        };
        let target = segment.target;
        let is_drop_target = active_drop_target.as_ref() == Some(&target);
        let segment_button = button(content)
            .padding([metrics.padding_y, metrics.horizontal_padding])
            .width(Length::Fill)
            .height(Length::Fixed(metrics.height))
            .style(move |theme, status| faded_button_style(theme, status, opacity, is_drop_target))
            .on_press(Message::BreadcrumbSegmentPressed(pane_id, target.clone()));
        // 中键和条目上的文件夹一样：在新标签页里打开（按住 Ctrl / Shift 是分屏）。
        let segment_target = mouse_area(segment_button)
            .on_middle_press(Message::OpenDirectoryFromMiddleClick(
                pane_id,
                target.clone(),
            ))
            .on_enter(Message::BreadcrumbDropTargetHovered(
                pane_id,
                target.clone(),
            ))
            .on_exit(Message::BreadcrumbDropTargetHoverCleared(
                pane_id,
                target.clone(),
            ))
            .on_release(Message::DropTargetReleased(pane_id, target.clone()));
        let segment_target: Element<'a, Message> = if registers_drop_targets {
            track_breadcrumb_drop_target(segment_target, pane_id, target)
        } else {
            segment_target.into()
        };

        measurements.push(match segment.kind {
            BreadcrumbSegmentKind::Home => BreadcrumbMeasurement::Home,
            BreadcrumbSegmentKind::Root | BreadcrumbSegmentKind::Name(_) => {
                BreadcrumbMeasurement::Text(display_text)
            }
        });
        children.push(segment_target);
    }

    Element::new(ElasticBreadcrumbs::new(children, measurements, viewport_width).metrics(metrics))
}

fn path_suggestions_panel<'a>(
    pane_id: BrowserPaneId,
    session: &'a crate::model::AddressEditingSession,
) -> Element<'a, Message> {
    let mut suggestions = Column::new().spacing(3).padding(4);
    for (index, suggestion) in session.suggestions.iter().enumerate() {
        suggestions = suggestions.push(path_suggestion_row(
            pane_id,
            suggestion,
            session.suggestion_selection == Some(index),
        ));
    }

    container(suggestions)
        .width(Length::Fill)
        .style(path_suggestions_style)
        .into()
}

fn path_suggestion_row(
    pane_id: BrowserPaneId,
    path: &Path,
    is_selected: bool,
) -> Element<'_, Message> {
    let label = path.to_string_lossy();
    let label = format_middle_ellipsized_text(label.as_ref(), PATH_SUGGESTION_MAX_CHARS);
    let item = container(readable_text(label).width(Length::Fill))
        .padding([5, 8])
        .width(Length::Fill);
    let item = if is_selected {
        item.style(selected_path_suggestion_item_style)
    } else {
        item.style(path_suggestion_item_style)
    };

    mouse_area(item)
        .on_press(Message::AddressSuggestionSelected(
            pane_id,
            path.to_path_buf(),
        ))
        .interaction(mouse::Interaction::Pointer)
        .into()
}

fn address_exit_snapshot(snapshot: &str, opacity: f32, look: InputLook) -> Element<'_, Message> {
    let metrics = look.metrics;
    let field = look.field;
    container(measured_middle_ellipsized_line(
        snapshot,
        metrics.text_size,
        metrics.line_height,
    ))
    .padding([metrics.padding_y, metrics.field_padding_x])
    .width(Length::Fill)
    .height(Length::Fixed(metrics.height))
    .style(move |theme| {
        let input_style = fade_text_input(
            field(theme, iced::widget::text_input::Status::Active),
            opacity,
        );
        iced::widget::container::Style {
            background: Some(input_style.background),
            text_color: Some(input_style.value),
            border: input_style.border,
            ..iced::widget::container::Style::default()
        }
    })
    .into()
}

/// 地址栏里的一段字：字号、行高跟着这条栏的尺寸，行高加上下的空正好是地址栏高。
fn bar_text<'a>(label: String, metrics: AddressBarMetrics) -> iced::widget::Text<'a> {
    readable_text(label).size(metrics.text_size).line_height(
        iced::widget::text::LineHeight::Absolute(iced::Pixels(metrics.line_height)),
    )
}

fn faded_icon<'a>(symbol: IconSymbol, size: f32, opacity: f32) -> Element<'a, Message> {
    symbol
        .view(size)
        .style(move |theme, status| {
            let mut style = icon_tone_style(IconTone::Normal)(theme, status);
            style.color = style.color.map(|color| scale_color_alpha(color, opacity));
            style
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bennu_theme::styles::address_bar_mask_style;
    use iced::widget::text_input;
    use iced::Theme;

    use crate::toolbar::ToolbarBar;

    /// 外框、编辑层、搜索框是同一个半透明底色，由渲染器叠出同一个颜色（顶部、底部条各是
    /// 各的样子，同一条栏里一致）；编辑层下面垫的是不透明窗口底色，面包屑透不过来。
    #[test]
    fn address_layers_share_the_field_tint_over_an_opaque_mask() {
        for (theme, bar) in [Theme::Light, Theme::Dark]
            .into_iter()
            .flat_map(|theme| [ToolbarBar::Top, ToolbarBar::Bottom].map(|bar| (theme.clone(), bar)))
        {
            let look = InputLook::of(bar);
            let search = (look.field)(&theme, text_input::Status::Active);
            let frame = (look.frame)(&theme);
            let editing = fade_text_input((look.field)(&theme, text_input::Status::Active), 1.0);

            assert_eq!(frame.background, Some(search.background));
            assert_eq!(frame.border, search.border);
            assert_eq!(editing.background, search.background);
            // 圆角不随状态变：聚焦时描的边和外框是同一个圆。
            for status in [
                text_input::Status::Active,
                text_input::Status::Hovered,
                text_input::Status::Focused { is_hovered: false },
                text_input::Status::Disabled,
            ] {
                assert_eq!(
                    (look.field)(&theme, status).border.radius,
                    bennu_theme::metrics::CONTROL_RADIUS.into()
                );
            }

            let Some(iced::Background::Color(mask)) = address_bar_mask_style(&theme).background
            else {
                panic!("the mask under the editing layer must be a solid color");
            };
            assert_eq!(mask.a, 1.0, "a translucent mask shows the breadcrumbs");
        }
    }
}
