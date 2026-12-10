//! 选择窗口左侧栏，与主程序侧栏同一个样子：行高、间距、分组标题、图标与名字、设备和网络行都来自
//! `bennu_theme::sidebar_rows`；数据与条目模型来自 `bennu-sidebar`。滚动遵守接线契约：widget id
//! 按请求路径命名空间（`SessionScrollRegion::Sidebar`）。

use bennu_localization::tr;
use bennu_sidebar::entries::selected_sidebar_device;
use bennu_sidebar::{
    tag_tree_rows, SidebarDeviceEntry, SidebarLocation, SidebarLocationKind,
    SidebarNetworkConnectionEntry, TagFold, TagTreeRow,
};
use bennu_preview::entry_icons::{favorite_icon, EntryIcon};
use bennu_preview::folder_looks::entry_icon_with_style;
use bennu_preview::tag_looks::tag_color_cluster;
use bennu_theme::controls::icon_button_style;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::{icon_tone_style, themed_icon, IconSymbol, IconTone};
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::sidebar_rows::{
    ellipsized_with_full_text, sidebar_icon_label, sidebar_label, sidebar_section_label,
    sidebar_status_label,
    SIDEBAR_ICON_SIZE, SIDEBAR_LABEL_SPACING, SIDEBAR_LIST_PADDING_BOTTOM,
    SIDEBAR_LIST_PADDING_TOP, SIDEBAR_LIST_PADDING_X, SIDEBAR_RESIZE_HANDLE_WIDTH,
    SIDEBAR_ROW_HEIGHT, SIDEBAR_ROW_PADDING_X, SIDEBAR_ROW_SPACING,
};
use bennu_theme::styles::{
    enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction, error_notification_style,
    hovered_sidebar_item_style, selected_sidebar_item_style,
};
use desktop_linux::{MountedNetworkLocation, NetworkMountState};
use iced::alignment::Vertical;
use iced::widget::{button, container, mouse_area, row, scrollable, Column, Space};
use iced::{Element, Length, Padding, Radians, Rotation, Theme};
use std::path::Path;

use crate::picker_session::phone_receive::PhoneReceiveMessage;
use crate::picker_session::scrollbar::scroll_id;
use crate::picker_session::sidebar_searches::tag_row_filter;
use crate::picker_session::{
    PickerSession, SearchSpec, SessionMessage, SessionScrollRegion, SidebarEntryId,
};

use super::readable_label;
use crate::picker_session::PickerLocation;

fn sidebar_row_style(selected: bool, hovered: bool) -> fn(&Theme) -> container::Style {
    if selected {
        selected_sidebar_item_style
    } else if hovered {
        hovered_sidebar_item_style
    } else {
        |_| container::Style::default()
    }
}

/// 位置行图标。与主程序侧栏同一张映射：侧边栏数据 crate 不依赖图标词汇，
/// 没有同时能看到两种类型的共享 crate，为一张 8 行的表不值得再建一个。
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

fn tone_for(selected: bool) -> IconTone {
    if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    }
}

/// 一行：主程序侧栏行的高度与内边距；悬停离开只清自己（进下一行可能先到）。
fn sidebar_item(
    content: impl Into<Element<'static, SessionMessage>>,
    selected: bool,
    hovered: bool,
    on_press: SessionMessage,
    entry: SidebarEntryId,
) -> Element<'static, SessionMessage> {
    mouse_area(
        container(content)
            .padding([0.0, SIDEBAR_ROW_PADDING_X])
            .height(Length::Fixed(SIDEBAR_ROW_HEIGHT))
            .align_y(Vertical::Center)
            .width(Length::Fill)
            .style(sidebar_row_style(selected, hovered)),
    )
    .on_press(on_press)
    .on_enter(SessionMessage::SidebarHoverChanged {
        entry: Some(entry.clone()),
    })
    .on_exit(SessionMessage::SidebarHoverLeft { entry })
    .interaction(iced::mouse::Interaction::Pointer)
    .into()
}

fn location_item(
    session: &PickerSession,
    icons: FileIconStyle,
    location: &SidebarLocation,
) -> Element<'static, SessionMessage> {
    let id = SidebarEntryId::Location(location.path.clone());
    let selected = session.target_directory() == Some(location.path.as_path());
    let hovered = session.sidebar().hovered.as_ref() == Some(&id);
    // 收藏夹整组是文件夹，跟着设置里的文件图标走；设了样式（颜色、小图标）就画成那样的文件夹，
    // 与主程序侧栏同。
    let symbol = location_icon_symbol(location);
    let icon = if location.kind.is_user_favorite() {
        favorite_icon(icons, &location.path, symbol)
    } else {
        EntryIcon::Monochrome(symbol)
    };
    let icon = entry_icon_with_style(
        icon,
        session.sidebar().folder_styles.get(&location.path),
        icon_tone_style(tone_for(selected)),
        SIDEBAR_ICON_SIZE,
        1.0,
    );
    sidebar_item(
        sidebar_icon_label(icon, &location.display_label()),
        selected,
        hovered,
        SessionMessage::SidebarLocationPressed {
            path: location.path.clone(),
        },
        id,
    )
}

fn trash_item(session: &PickerSession) -> Element<'static, SessionMessage> {
    let selected = *session.location() == PickerLocation::Trash;
    sidebar_item(
        sidebar_label(IconSymbol::Trash, &tr!("Trash"), tone_for(selected)),
        selected,
        session.sidebar().hovered.as_ref() == Some(&SidebarEntryId::Trash),
        SessionMessage::SidebarTrashPressed,
        SidebarEntryId::Trash,
    )
}

/// 开着的 Bennu 主窗口里看得见的一个文件夹：点了直接过去，不用再找一遍路径。名字是文件夹名，
/// 悬停看全路径。
fn bennu_folder_item(session: &PickerSession, folder: &Path) -> Element<'static, SessionMessage> {
    let id = SidebarEntryId::Location(folder.to_path_buf());
    let selected = session.target_directory() == Some(folder);
    let name = folder.file_name().map_or_else(
        || folder.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let label = row![
        bennu_theme::icons::themed_icon(
            IconSymbol::FolderOpen,
            tone_for(selected),
            SIDEBAR_ICON_SIZE
        ),
        bennu_theme::measured_text::measured_middle_ellipsized_text(
            name,
            bennu_theme::typography::BODY_SIZE
        ),
    ]
    .spacing(SIDEBAR_LABEL_SPACING)
    .align_y(iced::Alignment::Center);
    let item = sidebar_item(
        label,
        selected,
        session.sidebar().hovered.as_ref() == Some(&id),
        SessionMessage::SidebarLocationPressed {
            path: folder.to_path_buf(),
        },
        id,
    );
    bennu_theme::controls::tooltip(
        item,
        bennu_theme::controls::full_name_bubble(folder.display().to_string()),
        iced::widget::tooltip::Position::Right,
    )
}

/// 智能文件夹一行：放大镜加存下的写法，与主程序同。
fn smart_folder_item(session: &PickerSession, query: &str) -> Element<'static, SessionMessage> {
    let id = SidebarEntryId::SmartFolder(query.to_owned());
    let selected =
        *session.location() == PickerLocation::Search(SearchSpec::SmartFolder(query.to_owned()));
    sidebar_item(
        sidebar_label(IconSymbol::Search, query, tone_for(selected)),
        selected,
        session.sidebar().hovered.as_ref() == Some(&id),
        SessionMessage::SidebarSmartFolderPressed {
            query: query.to_owned(),
        },
        id,
    )
}

/// 标签一行：彩色圆点加名字，同名不同色各占一行，与主程序同。
/// 标签树的一行，画法与主程序同：按层缩进，同名不同色的圆点交叠成一簇，有下层的右边一个箭头。
fn tag_item(session: &PickerSession, tree_row: &TagTreeRow) -> Element<'static, SessionMessage> {
    let id = SidebarEntryId::Tag(tree_row.key.clone());
    let filter = tag_row_filter(tree_row);
    let selected = *session.location() == PickerLocation::Search(SearchSpec::Tag(filter.clone()));
    let mut label = row![
        container(tag_color_cluster(&tree_row.colors)).center_x(Length::Fixed(SIDEBAR_ICON_SIZE)),
        container(ellipsized_with_full_text(
            tree_row.label.clone(),
            bennu_theme::typography::BODY_SIZE
        ))
        .width(Length::Fill),
    ]
    .spacing(SIDEBAR_LABEL_SPACING)
    .align_y(iced::Alignment::Center)
    .padding(
        Padding::ZERO.left(tree_row.depth as f32 * (SIDEBAR_ICON_SIZE + SIDEBAR_LABEL_SPACING)),
    );
    if tree_row.fold != TagFold::Leaf {
        let turn = if tree_row.fold == TagFold::Unfolded {
            std::f32::consts::FRAC_PI_2
        } else {
            0.0
        };
        label = label.push(
            button(
                themed_icon(
                    IconSymbol::ChevronRight,
                    IconTone::Normal,
                    SIDEBAR_ICON_SIZE,
                )
                .rotation(Rotation::Floating(Radians(turn))),
            )
            .on_press(SessionMessage::SidebarTagFoldToggled {
                key: tree_row.key.clone(),
            })
            .padding([2, 5])
            .style(icon_button_style),
        );
    }
    sidebar_item(
        label,
        selected,
        session.sidebar().hovered.as_ref() == Some(&id),
        SessionMessage::SidebarTagPressed { filter },
        id,
    )
}

/// 从手机接收：开着二维码面板时算选中。
fn phone_receive_item(session: &PickerSession) -> Element<'static, SessionMessage> {
    let selected = session.phone_receive().is_some();
    sidebar_item(
        sidebar_label(
            IconSymbol::Smartphone,
            &tr!("Receive from Phone"),
            tone_for(selected),
        ),
        selected,
        session.sidebar().hovered.as_ref() == Some(&SidebarEntryId::PhoneReceive),
        SessionMessage::PhoneReceive(PhoneReceiveMessage::Requested),
        SidebarEntryId::PhoneReceive,
    )
}

fn device_item(
    session: &PickerSession,
    device: &SidebarDeviceEntry,
) -> Element<'static, SessionMessage> {
    let id = SidebarEntryId::Device(device.id.clone());
    // 当前目录所属设备高亮：最长挂载点前缀命中（共享判定，与主程序同源）。
    let selected = session
        .target_directory()
        .and_then(|directory| selected_sidebar_device(&session.sidebar().devices, directory))
        .is_some_and(|selected| selected.id == device.id);
    let tone = tone_for(selected);
    sidebar_item(
        sidebar_status_label(
            if device.locked {
                IconSymbol::Lock
            } else {
                IconSymbol::HardDrive
            },
            device.label.clone(),
            device.status_text(),
            device.is_mounted(),
            session.sidebar_device_is_mounting(&device.id),
            tone,
        ),
        selected,
        session.sidebar().hovered.as_ref() == Some(&id),
        SessionMessage::SidebarDevicePressed {
            id: device.id.clone(),
        },
        id,
    )
}

fn connection_item(
    session: &PickerSession,
    connection: &SidebarNetworkConnectionEntry,
) -> Element<'static, SessionMessage> {
    let id = SidebarEntryId::Connection(connection.id().clone());
    let selected = connection.mount_path().is_some_and(|mount_path| {
        session
            .target_directory()
            .is_some_and(|directory| directory.starts_with(mount_path))
    });
    let tone = tone_for(selected);
    sidebar_item(
        sidebar_status_label(
            IconSymbol::Link,
            connection.label(),
            connection.status_text(),
            connection.mount_path().is_some(),
            matches!(connection.state, NetworkMountState::Connecting),
            tone,
        ),
        selected,
        session.sidebar().hovered.as_ref() == Some(&id),
        SessionMessage::SidebarConnectionPressed {
            id: connection.id().clone(),
        },
        id,
    )
}

/// 连着、但没保存的网络位置：点开就进去。
fn unsaved_connection_item(
    session: &PickerSession,
    mounted: &MountedNetworkLocation,
) -> Element<'static, SessionMessage> {
    let id = SidebarEntryId::Location(mounted.path.clone());
    let selected = session
        .target_directory()
        .is_some_and(|directory| directory.starts_with(&mounted.path));
    let tone = tone_for(selected);
    sidebar_item(
        sidebar_status_label(
            IconSymbol::Link,
            mounted.label.clone(),
            mounted.location.uri.clone(),
            true,
            false,
            tone,
        ),
        selected,
        session.sidebar().hovered.as_ref() == Some(&id),
        SessionMessage::SidebarLocationPressed {
            path: mounted.path.clone(),
        },
        id,
    )
}

/// 侧边栏主体（含滚动接线与拖宽手柄），由 picker_window_view 组进
/// 顶层 row 的左段。宽度当次窗口有效，不持久化。
pub(super) fn sidebar_panel(
    session: &PickerSession,
    icons: FileIconStyle,
) -> Element<'static, SessionMessage> {
    let mut content = Column::new().spacing(SIDEBAR_ROW_SPACING).padding(Padding {
        top: SIDEBAR_LIST_PADDING_TOP,
        right: SIDEBAR_LIST_PADDING_X,
        bottom: SIDEBAR_LIST_PADDING_BOTTOM,
        left: SIDEBAR_LIST_PADDING_X,
    });
    let sidebar = session.sidebar();

    // 位置 + 回收站（与主程序同序）。
    for location in sidebar
        .locations
        .iter()
        .filter(|location| !location.kind.is_user_favorite())
    {
        content = content.push(location_item(session, icons, location));
    }
    content = content.push(trash_item(session));
    if session.offers_phone_receive() {
        content = content.push(phone_receive_item(session));
    }

    let favorites = sidebar
        .locations
        .iter()
        .filter(|location| location.kind.is_user_favorite())
        .collect::<Vec<_>>();
    if !favorites.is_empty() {
        content = content.push(sidebar_section_label(tr!("Favorites")));
        for location in favorites {
            content = content.push(location_item(session, icons, location));
        }
    }

    if !sidebar.bennu_folders.is_empty() {
        content = content.push(sidebar_section_label(tr!("Open in Bennu")));
        for folder in &sidebar.bennu_folders {
            content = content.push(bennu_folder_item(session, folder));
        }
    }

    if !sidebar.smart_folders.is_empty() {
        content = content.push(sidebar_section_label(tr!("Smart Folders")));
        for query in &sidebar.smart_folders {
            content = content.push(smart_folder_item(session, query));
        }
    }

    if !sidebar.tags.is_empty() {
        content = content.push(sidebar_section_label(tr!("Tags")));
        for tree_row in tag_tree_rows(&sidebar.tags, None, &sidebar.unfolded_tags) {
            content = content.push(tag_item(session, &tree_row));
        }
    }

    // 网络：保存的连接，再是连着、但没保存的位置。
    if !sidebar.connections.is_empty() || !sidebar.unsaved_connections.is_empty() {
        content = content.push(sidebar_section_label(tr!("Network")));
        for connection in &sidebar.connections {
            content = content.push(connection_item(session, connection));
        }
        for mounted in &sidebar.unsaved_connections {
            content = content.push(unsaved_connection_item(session, mounted));
        }
    }

    if !sidebar.devices.is_empty() {
        content = content.push(sidebar_section_label(tr!("Devices")));
        for device in &sidebar.devices {
            content = content.push(device_item(session, device));
        }
    }

    // 失败提示（挂载失败等；下次成功操作清除）。
    if let Some(notice) = sidebar.notice.clone() {
        content = content.push(
            container(readable_label(notice))
                .padding([4, 8])
                .width(Length::Fill)
                .style(error_notification_style),
        );
    }

    let region = SessionScrollRegion::Sidebar;
    let request_path = session.request_path().to_string();

    // 滚轮惯性在滚动控件里自己推进；widget id 按请求路径命名空间，多窗不串。
    let smooth = super::smooth_scroll_for(region);
    let scroller = scrollable(smooth.capture(content))
        .id(scroll_id(&request_path, region))
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style);

    let panel = container(smooth.drive(enhanced_scrollbar(scroller, ScrollbarAxis::Vertical)))
        .width(Length::Fill)
        .height(Length::Fill);

    // 宽度由窗口外壳按 sidebar_width 给；右边缘是拖宽手柄。
    row![panel, resize_handle()]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// 拖宽手柄：6px 窄条，左右光标语义；按下发 `SidebarResizeStarted`，
/// 增量与收尾由 main 层的指针簿记完成。
fn resize_handle() -> Element<'static, SessionMessage> {
    let handle = container(Space::new().width(Length::Fixed(SIDEBAR_RESIZE_HANDLE_WIDTH)))
        .width(Length::Fixed(SIDEBAR_RESIZE_HANDLE_WIDTH))
        .height(Length::Fill);
    mouse_area(handle)
        .on_press(SessionMessage::SidebarResizeStarted)
        .interaction(iced::mouse::Interaction::ResizingHorizontally)
        .into()
}
