use iced::widget::{button, container, mouse_area, row, scrollable, stack, Column, Row, Space};
use iced::{Alignment, Element, Length, Padding};

use crate::app::smooth_scroll::{smooth_scroll, smooth_scroll_id};
use crate::app::transfer::TransferMessage;
use crate::app::FileBrowser;
use crate::appearance::{
    enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction, hovered_sidebar_item_style,
    selected_sidebar_item_style, sidebar_bookmark_drop_slot_style,
};
use crate::config::FavoriteTransferDevice;
use crate::file_drag_hit_test_bounds::FileDragHitTestMarker;
use crate::file_drag_hit_test_marker::track_file_drag_hit_test_marker;
use crate::model::{
    BrowserLocation, FileDropTarget, Message, ScrollbarRegion, SidebarBookmarkDropSlot,
    SidebarLocation,
};
use crate::network_connections::{NetworkConnectionMessage, SidebarNetworkConnectionEntry};
use crate::sidebar_devices::SidebarDeviceEntry;
use bennu_preview::panel_text::readable_text;
use bennu_sidebar::SidebarLocationKind;
use bennu_theme::icons::IconSymbol;
use bennu_theme::measured_text::{
    measured_middle_ellipsized_text, measured_middle_ellipsized_text_with_hint,
};
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::styles::{muted_text_color, sidebar_item_button_style};
use iced::alignment::Vertical;
use iced::widget::tooltip::Position as TooltipPosition;

use super::local_send_tiles::device_icon;
use super::{tab_motion, themed_icon, IconTone, MENU_ICON_SIZE};
use bennu_theme::controls::{full_name_bubble, icon_button, icon_button_style, spinner, tooltip};
use bennu_theme::typography::{BODY_SIZE, BOLD, CAPTION_SIZE};

/// 位置行图标。侧边栏数据 crate 不依赖图标词汇，映射由两个宿主的视图各持一份
/// （portal 侧栏同一张表）：没有同时能看到两种类型的共享 crate，为一张 8 行的表不值得再建一个。
mod smart_folders;
mod tags;

fn location_icon_symbol(location: &SidebarLocation) -> IconSymbol {
    match location.kind {
        SidebarLocationKind::Home => IconSymbol::House,
        SidebarLocationKind::Desktop => IconSymbol::Monitor,
        SidebarLocationKind::Documents => IconSymbol::FileText,
        SidebarLocationKind::Downloads => IconSymbol::Download,
        SidebarLocationKind::Pictures => IconSymbol::FileImage,
        SidebarLocationKind::Music => IconSymbol::Music,
        SidebarLocationKind::Videos => IconSymbol::Video,
        SidebarLocationKind::Bookmark => IconSymbol::Bookmark,
    }
}

const SIDEBAR_RESIZE_HANDLE_WIDTH: f32 = 6.0;
const SIDEBAR_BOOKMARK_DROP_SLOT_HEIGHT: f32 = 3.0;
pub(super) const SIDEBAR_ROW_PADDING_X: f32 = 8.0;
pub(super) const SIDEBAR_LABEL_SPACING: f32 = 8.0;

// 侧栏列表的几何。拖动收藏调顺序时，动画按行高加间距一格一格地挪（app/sidebar_bookmarks），
// 所以行高必须固定，不能跟着字号变。拖放落点不靠这些常量，按量出来的位置算。
pub(crate) const SIDEBAR_ROW_HEIGHT: f32 = 32.0;
pub(crate) const SIDEBAR_ROW_SPACING: f32 = 2.0;
const SIDEBAR_SECTION_LABEL_HEIGHT: f32 = 30.0;
pub(super) const SIDEBAR_LIST_PADDING_TOP: f32 = 4.0;
pub(super) const SIDEBAR_LIST_PADDING_X: f32 = 8.0;
pub(super) const SIDEBAR_LIST_PADDING_BOTTOM: f32 = 12.0;

/// 侧栏顶栏右边：设置按钮。不写标题：窗口内容就是当前目录，标题没有新信息。
pub(crate) fn sidebar_settings_button() -> Element<'static, Message> {
    icon_button(themed_icon(
        IconSymbol::Settings,
        IconTone::Normal,
        MENU_ICON_SIZE,
    ))
    .on_press(Message::SettingsOpened)
    .into()
}

/// 侧栏顶栏下面的部分：可滚动的位置列表，右边缘是拖宽手柄。
pub(crate) fn sidebar_body(browser: &FileBrowser) -> Element<'_, Message> {
    let mut sidebar = Column::new().spacing(SIDEBAR_ROW_SPACING).padding(Padding {
        top: SIDEBAR_LIST_PADDING_TOP,
        right: SIDEBAR_LIST_PADDING_X,
        bottom: SIDEBAR_LIST_PADDING_BOTTOM,
        left: SIDEBAR_LIST_PADDING_X,
    });
    for location in browser
        .sidebar_locations
        .iter()
        .filter(|location| !location.kind.is_user_favorite())
    {
        sidebar = sidebar.push(sidebar_location_item(browser, location));
    }
    sidebar = sidebar
        .push(sidebar_trash_item(browser))
        .push(sidebar_local_send_item(browser));
    for favorite in &browser.user_config().transfer_favorite_devices {
        sidebar = sidebar.push(sidebar_local_send_device_item(browser, favorite));
    }
    if let Some(favorites) = sidebar_favorites_section(browser) {
        sidebar = sidebar.push(favorites);
    }
    if let Some(smart_folders) = smart_folders::smart_folders_section(browser) {
        sidebar = sidebar.push(smart_folders);
    }
    if let Some(tags) = tags::tags_section(browser) {
        sidebar = sidebar.push(tags);
    }

    sidebar = append_sidebar_network_connections(sidebar, browser);
    sidebar = append_sidebar_devices(sidebar, browser);

    let scrollbar_region = ScrollbarRegion::Sidebar;
    let smooth = smooth_scroll(&scrollbar_region);
    let sidebar_scroller = scrollable(smooth.capture(sidebar))
        .id(smooth_scroll_id(&scrollbar_region))
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style)
        .height(Length::Fill);
    let sidebar_scroller = smooth.drive(enhanced_scrollbar(
        sidebar_scroller,
        ScrollbarAxis::Vertical,
    ));
    let sidebar_content_panel = container(sidebar_scroller)
        .width(Length::Fill)
        .height(Length::Fill);

    // 外层一直包着：拖动时才按条件包一层会改控件树，侧栏的滚动状态会被重建。
    let sidebar_content = mouse_area(sidebar_content_panel);
    let sidebar_content = if browser
        .file_drag
        .as_ref()
        .is_some_and(|file_drag| file_drag.is_dragging())
    {
        sidebar_content
            .on_move(|_| Message::SidebarPointerMoved)
            .on_exit(Message::SidebarPointerExited)
    } else {
        sidebar_content
    };

    row![sidebar_content, sidebar_resize_handle()]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn append_sidebar_devices<'a>(
    mut sidebar: Column<'a, Message>,
    browser: &'a FileBrowser,
) -> Column<'a, Message> {
    if browser.sidebar_devices.devices.is_empty()
        && browser.sidebar_devices.provider_failures.is_empty()
        && !browser.sidebar_devices.is_loading()
    {
        return sidebar;
    }

    sidebar = sidebar.push(sidebar_section_label(tr!("Devices")));
    for device in &browser.sidebar_devices.devices {
        sidebar = sidebar.push(sidebar_device_item(browser, device));
    }

    if let Some(message) =
        sidebar_device_provider_failure_message(&browser.sidebar_devices.provider_failures)
    {
        sidebar = sidebar.push(sidebar_message_row(message));
    } else if browser.sidebar_devices.devices.is_empty() && browser.sidebar_devices.is_loading() {
        sidebar = sidebar.push(sidebar_message_row(tr!("Loading devices...")));
    }

    sidebar
}

fn append_sidebar_network_connections<'a>(
    mut sidebar: Column<'a, Message>,
    browser: &'a FileBrowser,
) -> Column<'a, Message> {
    sidebar = sidebar.push(sidebar_network_section_header());
    sidebar = sidebar.push(sidebar_network_neighborhood_item(browser));
    for connection in &browser.network_connections.entries {
        sidebar = sidebar.push(sidebar_network_connection_item(browser, connection));
    }
    for mounted in &browser.network_connections.unsaved {
        sidebar = sidebar.push(sidebar_unsaved_network_location_item(browser, mounted));
    }

    if browser.network_connections.entries.is_empty()
        && browser.network_connections.unsaved.is_empty()
    {
        sidebar = sidebar.push(sidebar_message_row(tr!("No saved connections")));
    } else if browser.network_connections.unavailable.is_some() {
        sidebar = sidebar.push(sidebar_message_row(tr!("Network status unavailable")));
    }

    sidebar
}

fn sidebar_network_section_header() -> Element<'static, Message> {
    row![
        container(section_label_text(tr!("Network")))
            .padding([0.0, SIDEBAR_ROW_PADDING_X])
            .width(Length::Fill),
        button(themed_icon(
            IconSymbol::Plus,
            IconTone::Normal,
            MENU_ICON_SIZE
        ))
        .on_press(Message::NetworkConnection(
            NetworkConnectionMessage::AddRequested
        ))
        .padding([2, 5])
        .style(icon_button_style),
    ]
    .height(Length::Fixed(SIDEBAR_SECTION_LABEL_HEIGHT))
    .align_y(Alignment::End)
    .into()
}

fn sidebar_resize_handle() -> Element<'static, Message> {
    let handle = container(Space::new().width(Length::Fixed(SIDEBAR_RESIZE_HANDLE_WIDTH)))
        .width(Length::Fixed(SIDEBAR_RESIZE_HANDLE_WIDTH))
        .height(Length::Fill);

    mouse_area(handle)
        .on_press(Message::SidebarResizeStarted)
        .on_release(Message::DragSelectionFinished)
        .interaction(iced::mouse::Interaction::ResizingHorizontally)
        .into()
}

fn sidebar_location_item<'a>(
    browser: &'a FileBrowser,
    location: &'a SidebarLocation,
) -> Element<'a, Message> {
    sidebar_location_item_content(browser, location, None)
}

fn sidebar_location_item_with_index<'a>(
    browser: &'a FileBrowser,
    location: &'a SidebarLocation,
    favorite_index: usize,
) -> Element<'a, Message> {
    sidebar_location_item_content(browser, location, Some(favorite_index))
}

fn sidebar_location_item_content<'a>(
    browser: &'a FileBrowser,
    location: &'a SidebarLocation,
    favorite_index: Option<usize>,
) -> Element<'a, Message> {
    let presentation = sidebar_presentation(browser, location);
    let tone = if presentation.is_selected() {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    let is_favorite = favorite_index.is_some();
    let label = location.display_label();

    // 收藏的文件夹设了样式（颜色、小图标）就画成那样的文件夹。
    let label_row = match browser
        .folder_styles
        .get(&location.path)
        .filter(|_| location.kind.is_user_favorite())
    {
        Some(style) => row![
            crate::folder_looks::styled_folder_icon(
                style,
                sidebar_icon_tone(tone),
                MENU_ICON_SIZE,
                1.0
            ),
            ellipsized_with_full_text(label.to_owned(), BODY_SIZE)
        ]
        .spacing(SIDEBAR_LABEL_SPACING)
        .align_y(Alignment::Center),
        None => sidebar_label(location_icon_symbol(location), &label, tone),
    };
    let item_container = container(label_row)
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
        .align_y(Vertical::Center)
        .width(Length::Fill);
    let item_container = match presentation {
        SidebarPresentation::Selected => item_container.style(selected_sidebar_item_style),
        SidebarPresentation::Hovered => item_container.style(hovered_sidebar_item_style),
        SidebarPresentation::Normal => item_container,
    };

    let item_container = if let Some(favorite_index) = favorite_index {
        with_drop_line(
            item_container,
            favorite_row_drop_line(browser, favorite_index),
        )
    } else {
        item_container.into()
    };
    let item_content: Element<'a, Message> = if is_favorite {
        tab_motion::translated(
            item_container,
            0.0,
            browser.sidebar_bookmark_motion_offset(location.path.as_path()),
        )
    } else {
        item_container.into()
    };

    let item = mouse_area(item_content)
        .on_enter(if is_favorite {
            Message::SidebarBookmarkEntered(location.path.clone())
        } else {
            Message::SidebarHovered(location.path.clone())
        })
        .on_exit(Message::SidebarHoverCleared(location.path.clone()))
        .on_middle_press(Message::OpenDirectoryFromMiddleClick(
            browser.active_pane_id(),
            location.path.clone(),
        ))
        .on_press(if is_favorite {
            Message::SidebarBookmarkPressed(location.path.clone())
        } else {
            Message::NavigateTo(location.path.clone())
        })
        .on_release(if is_favorite && browser.file_drag.is_none() {
            Message::SidebarBookmarkReleased
        } else {
            Message::DragSelectionFinished
        })
        .interaction(iced::mouse::Interaction::Pointer);
    let item = if is_favorite {
        item.on_right_press(Message::SidebarBookmarkRightClicked(location.path.clone()))
    } else {
        item
    };

    track_file_drag_hit_test_marker(
        item,
        FileDragHitTestMarker::SidebarDirectory {
            directory: location.path.clone(),
            favorite_index,
        },
    )
}

/// 收藏区：「收藏夹」标题 + 收藏行。整区量一个矩形，拖入落点按它和里面的行算
/// （`favorite_drop_target`）：标题插到最前，行的上下沿和行间缝插在那里，最后一行的下沿加到最后。
fn sidebar_favorites_section(browser: &FileBrowser) -> Option<Element<'_, Message>> {
    let favorites = browser
        .sidebar_locations
        .iter()
        .filter(|location| location.kind.is_user_favorite())
        .collect::<Vec<_>>();
    if favorites.is_empty() && !browser.can_drop_sidebar_bookmark() {
        return None;
    }
    // 收藏夹为空时只有标题能接，插入线画在标题底下。
    let label_line = (favorites.is_empty()
        && browser.sidebar_bookmark_drop_slot
            == Some(SidebarBookmarkDropSlot::Insert { index: 0 }))
    .then_some(DropLineEdge::Bottom);
    let mut section = Column::new()
        .spacing(SIDEBAR_ROW_SPACING)
        .push(with_drop_line(
            sidebar_section_label(tr!("Favorites")),
            label_line,
        ));
    for (index, location) in favorites.iter().enumerate() {
        section = section.push(sidebar_location_item_with_index(browser, location, index));
    }
    Some(track_file_drag_hit_test_marker(
        section,
        FileDragHitTestMarker::SidebarFavorites,
    ))
}

#[derive(Debug, Clone, Copy)]
enum DropLineEdge {
    Top,
    Bottom,
}

/// 插到第 i 个位置时线画在哪一行：第一个位置在第一行顶上，其余在前一行底下（加到最后就是
/// 最后一行底下）。
fn favorite_row_drop_line(browser: &FileBrowser, favorite_index: usize) -> Option<DropLineEdge> {
    let SidebarBookmarkDropSlot::Insert { index } = browser.sidebar_bookmark_drop_slot?;
    if index == 0 && favorite_index == 0 {
        Some(DropLineEdge::Top)
    } else if index == favorite_index + 1 {
        Some(DropLineEdge::Bottom)
    } else {
        None
    }
}

fn with_drop_line<'a>(
    content: impl Into<Element<'a, Message>>,
    edge: Option<DropLineEdge>,
) -> Element<'a, Message> {
    let Some(edge) = edge else {
        return content.into();
    };
    let line = container(Space::new().height(Length::Fixed(SIDEBAR_BOOKMARK_DROP_SLOT_HEIGHT)))
        .height(Length::Fixed(SIDEBAR_BOOKMARK_DROP_SLOT_HEIGHT))
        .width(Length::Fill)
        .style(sidebar_bookmark_drop_slot_style);
    let aligned_line = match edge {
        DropLineEdge::Top => container(line).align_top(Length::Fill),
        DropLineEdge::Bottom => container(line).align_bottom(Length::Fill),
    };
    stack([content.into(), aligned_line.into()])
        .width(Length::Fill)
        .into()
}

fn sidebar_device_provider_failure_message(
    failures: &[desktop_linux::StorageDeviceProviderFailure],
) -> Option<String> {
    match failures {
        [] => None,
        [failure] => Some(match failure.provider {
            desktop_linux::StorageDeviceProvider::Udisks => tr!("UDisks devices unavailable"),
            desktop_linux::StorageDeviceProvider::Gvfs => tr!("GVfs devices unavailable"),
        }),
        _ => Some(tr!("Some device providers unavailable")),
    }
}

fn sidebar_device_item<'a>(
    browser: &'a FileBrowser,
    device: &'a SidebarDeviceEntry,
) -> Element<'a, Message> {
    let presentation = sidebar_device_presentation(browser, device);
    let tone = if presentation.is_selected() {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    let pending = browser.sidebar_devices.is_action_pending(&device.id);

    let item_container = container(sidebar_device_label(device, pending, tone))
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
        .align_y(Vertical::Center)
        .width(Length::Fill);
    let item_container = match presentation {
        SidebarPresentation::Selected => item_container.style(selected_sidebar_item_style),
        SidebarPresentation::Hovered => item_container.style(hovered_sidebar_item_style),
        SidebarPresentation::Normal => item_container,
    };

    mouse_area(item_container)
        .on_enter(Message::SidebarDeviceHovered(device.id.clone()))
        .on_exit(Message::SidebarDeviceHoverCleared(device.id.clone()))
        .on_middle_press(Message::SidebarDeviceMiddlePressed(
            browser.active_pane_id(),
            device.id.clone(),
        ))
        .on_press(Message::SidebarDevicePressed(device.id.clone()))
        .on_right_press(Message::SidebarDeviceRightClicked(device.id.clone()))
        .on_release(Message::DragSelectionFinished)
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

fn sidebar_network_connection_item<'a>(
    browser: &'a FileBrowser,
    connection: &'a SidebarNetworkConnectionEntry,
) -> Element<'a, Message> {
    let presentation = sidebar_network_connection_presentation(browser, connection);
    let tone = if presentation.is_selected() {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    let pending = browser.network_connections.is_pending(connection.id());

    let item_container = container(sidebar_network_connection_label(connection, pending, tone))
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
        .align_y(Vertical::Center)
        .width(Length::Fill);
    let item_container = match presentation {
        SidebarPresentation::Selected => item_container.style(selected_sidebar_item_style),
        SidebarPresentation::Hovered => item_container.style(hovered_sidebar_item_style),
        SidebarPresentation::Normal => item_container,
    };

    mouse_area(item_container)
        .on_enter(Message::NetworkConnection(
            NetworkConnectionMessage::Hovered(connection.id().clone()),
        ))
        .on_exit(Message::NetworkConnection(
            NetworkConnectionMessage::HoverCleared(connection.id().clone()),
        ))
        .on_middle_press(Message::NetworkConnection(
            NetworkConnectionMessage::MiddlePressed(
                browser.active_pane_id(),
                connection.id().clone(),
            ),
        ))
        .on_press(Message::NetworkConnection(
            NetworkConnectionMessage::Pressed(connection.id().clone()),
        ))
        .on_right_press(Message::NetworkConnection(
            NetworkConnectionMessage::RightClicked(connection.id().clone()),
        ))
        .on_release(Message::DragSelectionFinished)
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// 「局域网」：在文件区里看局域网里的电脑；看着其中任何一处时算选中。
fn sidebar_network_neighborhood_item(browser: &FileBrowser) -> Element<'_, Message> {
    use crate::app::network_neighborhood::NetworkNeighborhoodMessage;
    let selected = browser.tab().location.network_neighborhood().is_some();
    let tone = if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    button(
        container(sidebar_label(
            IconSymbol::Network,
            &tr!("Local Network"),
            tone,
        ))
        .height(Length::Fill)
        .align_y(Vertical::Center),
    )
    .on_press(Message::NetworkNeighborhood(
        NetworkNeighborhoodMessage::Shown(desktop_linux::NetworkNeighborhood::whole_network()),
    ))
    .padding([0.0, SIDEBAR_ROW_PADDING_X])
    .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
    .width(Length::Fill)
    .style(move |theme, status| sidebar_item_button_style(theme, status, selected))
    .into()
}

/// 连着、但没保存的网络位置（地址栏里连的、别的程序连的）：断开就不显示了。
fn sidebar_unsaved_network_location_item<'a>(
    browser: &'a FileBrowser,
    mounted: &'a desktop_linux::MountedNetworkLocation,
) -> Element<'a, Message> {
    let selected = browser
        .tab()
        .current_directory()
        .is_some_and(|directory| directory.starts_with(&mounted.path));
    let presentation = if selected {
        SidebarPresentation::Selected
    } else if browser.hovered_sidebar.as_deref() == Some(mounted.path.as_path()) {
        SidebarPresentation::Hovered
    } else {
        SidebarPresentation::Normal
    };
    let tone = if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    let label = sidebar_status_label(
        IconSymbol::Link,
        mounted.label.clone(),
        mounted.location.uri.clone(),
        true,
        false,
        tone,
    );
    let item_container = container(label)
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
        .align_y(Vertical::Center)
        .width(Length::Fill);
    let item_container = match presentation {
        SidebarPresentation::Selected => item_container.style(selected_sidebar_item_style),
        SidebarPresentation::Hovered => item_container.style(hovered_sidebar_item_style),
        SidebarPresentation::Normal => item_container,
    };

    mouse_area(item_container)
        .on_enter(Message::SidebarHovered(mounted.path.clone()))
        .on_exit(Message::SidebarHoverCleared(mounted.path.clone()))
        .on_middle_press(Message::OpenDirectoryFromMiddleClick(
            browser.active_pane_id(),
            mounted.path.clone(),
        ))
        .on_press(Message::NavigateTo(mounted.path.clone()))
        .on_right_press(Message::NetworkConnection(
            NetworkConnectionMessage::UnsavedRightClicked(mounted.clone()),
        ))
        .on_release(Message::DragSelectionFinished)
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

fn sidebar_trash_item(browser: &FileBrowser) -> Element<'_, Message> {
    let trash_presentation = if browser.tab().location == BrowserLocation::Trash {
        SidebarPresentation::Selected
    } else if browser.sidebar_trash_hovered {
        SidebarPresentation::Hovered
    } else {
        SidebarPresentation::Normal
    };
    let trash_tone = if trash_presentation.is_selected() {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    let trash_label = tr!("Trash");
    let trash_container = container(sidebar_label(IconSymbol::Trash, &trash_label, trash_tone))
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
        .align_y(Vertical::Center)
        .width(Length::Fill);
    let trash_container = match trash_presentation {
        SidebarPresentation::Selected => trash_container.style(selected_sidebar_item_style),
        SidebarPresentation::Hovered => trash_container.style(hovered_sidebar_item_style),
        SidebarPresentation::Normal => trash_container,
    };
    mouse_area(trash_container)
        .on_enter(Message::SidebarTrashHovered)
        .on_exit(Message::SidebarTrashHoverCleared)
        .on_press(Message::TrashOpened)
        .on_middle_press(Message::OpenTrashInNewTab(browser.active_pane_id()))
        .on_release(Message::DragSelectionFinished)
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// LocalSend 入口：点开窗口；拖上来的文件进待发列表。
fn sidebar_local_send_item(browser: &FileBrowser) -> Element<'_, Message> {
    sidebar_local_send_row(
        browser,
        sidebar_label(IconSymbol::Send, &tr!("LocalSend"), IconTone::Normal),
        SIDEBAR_ROW_PADDING_X,
        FileDropTarget::LocalSend,
    )
}

/// LocalSend 下面一台收藏的设备：点开窗口；文件拖上来松手直接发给它。不显示在不在线：
/// 松手时的发送本身就是检测。
fn sidebar_local_send_device_item<'a>(
    browser: &'a FileBrowser,
    favorite: &'a FavoriteTransferDevice,
) -> Element<'a, Message> {
    sidebar_local_send_row(
        browser,
        sidebar_label(
            device_icon(favorite.device_type.as_deref()),
            &favorite.alias,
            IconTone::Normal,
        ),
        // 图标和“LocalSend”几个字对齐，看得出是它下面的。
        SIDEBAR_ROW_PADDING_X + MENU_ICON_SIZE + SIDEBAR_LABEL_SPACING,
        FileDropTarget::LocalSendDevice(favorite.fingerprint.clone()),
    )
}

/// LocalSend 的侧栏行：点开窗口，文件拖到上面时和指针悬停一样高亮。它们不是路径，悬停用
/// 按钮自身的状态出样式，不往按路径记的 `hovered_sidebar` 里塞假路径。
fn sidebar_local_send_row<'a>(
    browser: &FileBrowser,
    label: Row<'static, Message>,
    indent: f32,
    drop_target: FileDropTarget,
) -> Element<'a, Message> {
    let drop_hovered = browser
        .file_drop_session
        .as_ref()
        .is_some_and(|session| session.hovered_target.as_ref() == Some(&drop_target));
    let item = button(
        container(label)
            .height(Length::Fill)
            .align_y(Vertical::Center),
    )
    .on_press(Message::Transfer(TransferMessage::LocalSendWindowRequested))
    .padding(Padding {
        top: 0.0,
        right: SIDEBAR_ROW_PADDING_X,
        bottom: 0.0,
        left: indent,
    })
    .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
    .width(Length::Fill)
    .style(sidebar_row_button_style(drop_hovered));
    // 应用内拖拽在这里松手时要结束拖拽（同其他侧栏行）；按钮只在自己被按下时
    // 才吃掉松开事件，拖拽经过时不会。
    track_file_drag_hit_test_marker(
        mouse_area(item).on_release(Message::DragSelectionFinished),
        FileDragHitTestMarker::SidebarLocalSend {
            target: drop_target,
        },
    )
}

/// 不是路径的侧栏行（LocalSend、智能文件夹）：悬停、按下用按钮自身的状态高亮，文件拖到上面时
/// （`drop_hovered`）也高亮。
fn sidebar_row_button_style(
    drop_hovered: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |theme, status| {
        let highlighted =
            drop_hovered || matches!(status, button::Status::Hovered | button::Status::Pressed);
        let surface = if highlighted {
            hovered_sidebar_item_style(theme)
        } else {
            container::Style::default()
        };
        button::Style {
            background: surface.background,
            text_color: surface
                .text_color
                .unwrap_or_else(|| theme.extended_palette().background.base.text),
            border: surface.border,
            shadow: surface.shadow,
            snap: surface.snap,
        }
    }
}

/// 分组标题（收藏夹、网络、设备）：小号粗体灰字，固定高度——收藏夹拖放落点按它算。
fn sidebar_section_label(label: String) -> Element<'static, Message> {
    container(section_label_text(label))
        .padding([0.0, SIDEBAR_ROW_PADDING_X])
        .height(Length::Fixed(SIDEBAR_SECTION_LABEL_HEIGHT))
        .align_y(Vertical::Bottom)
        .width(Length::Fill)
        .into()
}

fn section_label_text(label: String) -> Element<'static, Message> {
    readable_text(label)
        .size(CAPTION_SIZE)
        .font(BOLD)
        .style(|theme: &iced::Theme| iced::widget::text::Style {
            color: Some(crate::appearance::muted_text_color(theme)),
        })
        .into()
}

fn sidebar_message_row(message: String) -> Element<'static, Message> {
    container(readable_text(message))
        .padding([4, 8])
        .width(Length::Fill)
        .into()
}

fn sidebar_presentation(browser: &FileBrowser, location: &SidebarLocation) -> SidebarPresentation {
    if browser.tab().current_directory() == Some(location.path.as_path()) {
        SidebarPresentation::Selected
    } else if browser.hovered_sidebar.as_ref() == Some(&location.path) {
        SidebarPresentation::Hovered
    } else {
        SidebarPresentation::Normal
    }
}

fn sidebar_device_presentation(
    browser: &FileBrowser,
    device: &SidebarDeviceEntry,
) -> SidebarPresentation {
    if browser.sidebar_device_is_selected(&device.id) {
        SidebarPresentation::Selected
    } else if browser.hovered_sidebar_device.as_ref() == Some(&device.id) {
        SidebarPresentation::Hovered
    } else {
        SidebarPresentation::Normal
    }
}

fn sidebar_network_connection_presentation(
    browser: &FileBrowser,
    connection: &SidebarNetworkConnectionEntry,
) -> SidebarPresentation {
    if browser.network_connection_is_selected(connection.id()) {
        SidebarPresentation::Selected
    } else if browser.hovered_network_connection.as_ref() == Some(connection.id()) {
        SidebarPresentation::Hovered
    } else {
        SidebarPresentation::Normal
    }
}

#[derive(Debug, Clone, Copy)]
enum SidebarPresentation {
    Normal,
    Hovered,
    Selected,
}

impl SidebarPresentation {
    fn is_selected(self) -> bool {
        matches!(self, Self::Selected)
    }
}

/// 侧栏一行放不下的名字、说明：中间省略，鼠标停一会儿显示全文。
fn ellipsized_with_full_text(content: String, size: f32) -> Element<'static, Message> {
    measured_middle_ellipsized_text_with_hint(content.clone(), size, full_name_bubble(content))
}

fn sidebar_icon_tone(tone: IconTone) -> crate::file_entry_view::FileEntryIconTone {
    match tone {
        IconTone::Selected => crate::file_entry_view::FileEntryIconTone::Selected,
        _ => crate::file_entry_view::FileEntryIconTone::Normal,
    }
}

fn sidebar_label(icon: IconSymbol, label: &str, tone: IconTone) -> Row<'static, Message> {
    row![
        themed_icon(icon, tone, MENU_ICON_SIZE),
        ellipsized_with_full_text(label.to_owned(), BODY_SIZE)
    ]
    .spacing(SIDEBAR_LABEL_SPACING)
    .align_y(Alignment::Center)
}

fn sidebar_device_label(
    device: &SidebarDeviceEntry,
    pending: bool,
    tone: IconTone,
) -> Element<'static, Message> {
    let icon = if device.locked {
        IconSymbol::Lock
    } else {
        IconSymbol::HardDrive
    };
    sidebar_status_label(
        icon,
        device.label.clone(),
        device.status_text(),
        device.is_mounted(),
        pending,
        tone,
    )
}

fn sidebar_network_connection_label(
    connection: &SidebarNetworkConnectionEntry,
    pending: bool,
    tone: IconTone,
) -> Element<'static, Message> {
    sidebar_status_label(
        IconSymbol::Link,
        connection.label(),
        connection.status_text(),
        connection.mount_path().is_some(),
        pending,
        tone,
    )
}

/// 设备、网络位置这类有状态的行：和别的行一样只有一行名字。没挂载、没连接的整行变灰；
/// 正在挂载、连接、解锁时图标换成转圈；挂载点、大小、状态放在悬停提示里名字下面。
fn sidebar_status_label(
    icon: IconSymbol,
    label: String,
    status: String,
    available: bool,
    pending: bool,
    tone: IconTone,
) -> Element<'static, Message> {
    let status = if pending { tr!("Working...") } else { status };
    let icon: Element<'static, Message> = if pending {
        spinner(MENU_ICON_SIZE)
    } else if available {
        themed_icon(icon, tone, MENU_ICON_SIZE).into()
    } else {
        themed_icon(icon, IconTone::Muted, MENU_ICON_SIZE).into()
    };
    let mut name = container(measured_middle_ellipsized_text(label.clone(), BODY_SIZE));
    if !available {
        name = name.style(|theme| container::Style {
            text_color: Some(muted_text_color(theme)),
            ..container::Style::default()
        });
    }
    tooltip(
        row![icon, name]
            .spacing(SIDEBAR_LABEL_SPACING)
            .align_y(Alignment::Center),
        full_name_bubble(format!("{label}\n{status}")),
        TooltipPosition::Bottom,
    )
}
