//! 选择窗口左侧栏：分节（位置/收藏/网络/设备）+ 行 + 垃圾桶 + 失败
//! 提示。数据与条目模型全部来自 `bennu-sidebar`，样式一律 bennu-theme
//! （portal 视觉词汇契约：禁本地配色）。滚动遵守接线契约：widget id
//! 按请求路径命名空间（`SessionScrollRegion::Sidebar`）。

use bennu_sidebar::entries::selected_sidebar_device;
use bennu_sidebar::{
    SidebarDeviceEntry, SidebarLocation, SidebarLocationKind, SidebarNetworkConnectionEntry,
};
use bennu_theme::controls::{full_name_bubble, spinner, tooltip};
use bennu_theme::icons::{icon_tone_style, IconSymbol, IconTone};
use bennu_theme::measured_text::measured_middle_ellipsized_text;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::styles::{
    enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction, error_notification_style,
    hovered_sidebar_item_style, muted_text_color, selected_sidebar_item_style,
};
use desktop_linux::{MountedNetworkLocation, NetworkMountState};
use iced::widget::tooltip::Position as TooltipPosition;
use iced::widget::{column, container, mouse_area, row, scrollable, Space};
use iced::{alignment, Element, Length, Theme};

use crate::picker_session::scrollbar::scroll_id;
use crate::picker_session::{PickerSession, SessionMessage, SessionScrollRegion, SidebarEntryId};

use super::readable_label;
use crate::picker_session::PickerLocation;
use bennu_theme::typography::BODY_SIZE;

/// 行图标尺寸（与主软件 MENU_ICON_SIZE 同值）。
const SIDEBAR_ICON_SIZE: f32 = 16.0;
/// 拖宽手柄宽度。
const SIDEBAR_RESIZE_HANDLE_WIDTH: f32 = 6.0;

/// 标准位置的中文文案：主程序经 bennu-localization 翻译同一批键；
/// portal 无本地化层，取同一份中文（portal 既有 UI 文案即中文）。
fn location_label(location: &SidebarLocation) -> String {
    match location.kind {
        SidebarLocationKind::Home => "主目录".to_string(),
        SidebarLocationKind::Desktop => "桌面".to_string(),
        SidebarLocationKind::Documents => "文档".to_string(),
        SidebarLocationKind::Downloads => "下载".to_string(),
        SidebarLocationKind::Pictures => "图片".to_string(),
        SidebarLocationKind::Music => "音乐".to_string(),
        SidebarLocationKind::Videos => "视频".to_string(),
        // 收藏（配置/GTK 书签）保留用户自定义标签，与主程序一致。
        SidebarLocationKind::Bookmark => location.label.clone(),
    }
}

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

/// 行内容：图标 + 单行省略标签（像素测量组件，主程序侧栏同规则）。
fn sidebar_label(
    symbol: IconSymbol,
    label: String,
    tone: IconTone,
    label_size: f32,
) -> Element<'static, SessionMessage> {
    row![
        symbol.view(SIDEBAR_ICON_SIZE).style(icon_tone_style(tone)),
        measured_middle_ellipsized_text(label, label_size)
    ]
    .spacing(8)
    .align_y(alignment::Vertical::Center)
    .into()
}

/// 设备/网络行：和位置行一样一行名字（主程序侧栏同规则）。没挂载、没连接的整行变灰，
/// 正在挂载、连接、解锁时图标换成转圈；挂载点、大小、状态放在悬停提示里。
fn status_label(
    symbol: IconSymbol,
    label: String,
    status: String,
    available: bool,
    pending: bool,
    tone: IconTone,
) -> Element<'static, SessionMessage> {
    let status = if pending {
        "处理中...".to_string()
    } else {
        status
    };
    let icon: Element<'static, SessionMessage> = if pending {
        spinner(SIDEBAR_ICON_SIZE)
    } else {
        let tone = if available { tone } else { IconTone::Muted };
        symbol
            .view(SIDEBAR_ICON_SIZE)
            .style(icon_tone_style(tone))
            .into()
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
            .spacing(8)
            .align_y(alignment::Vertical::Center),
        full_name_bubble(format!("{label}\n{status}")),
        TooltipPosition::Bottom,
    )
}

fn sidebar_item(
    content: Element<'static, SessionMessage>,
    selected: bool,
    hovered: bool,
    on_press: SessionMessage,
    entry: SidebarEntryId,
) -> Element<'static, SessionMessage> {
    mouse_area(
        container(content)
            .padding([6, 8])
            .width(Length::Fill)
            .style(sidebar_row_style(selected, hovered)),
    )
    .on_press(on_press)
    .on_enter(SessionMessage::SidebarHoverChanged {
        entry: Some(entry.clone()),
    })
    .on_exit(SessionMessage::SidebarHoverChanged { entry: None })
    .interaction(iced::mouse::Interaction::Pointer)
    .into()
}

fn section_label(label: &str) -> Element<'static, SessionMessage> {
    container(readable_label(label.to_string()))
        .padding([4, 8])
        .width(Length::Fill)
        .into()
}

fn location_item(
    session: &PickerSession,
    location: &SidebarLocation,
    is_favorite: bool,
) -> Element<'static, SessionMessage> {
    let id = SidebarEntryId::Location(location.path.clone());
    let selected = session.target_directory() == Some(location.path.as_path());
    let hovered = session.sidebar().hovered.as_ref() == Some(&id);
    let tone = if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    // 收藏显示自定义标签，标准位置显示本地化名（主程序同规则）。
    let label = if is_favorite {
        location.label.clone()
    } else {
        location_label(location)
    };
    sidebar_item(
        sidebar_label(location_icon_symbol(location), label, tone, BODY_SIZE),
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
    let tone = if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    sidebar_item(
        sidebar_label(IconSymbol::Trash, "回收站".to_string(), tone, BODY_SIZE),
        selected,
        session.sidebar().hovered.as_ref() == Some(&SidebarEntryId::Trash),
        SessionMessage::SidebarTrashPressed,
        SidebarEntryId::Trash,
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
    let tone = if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    sidebar_item(
        status_label(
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
    let tone = if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    sidebar_item(
        status_label(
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
    let tone = if selected {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    sidebar_item(
        status_label(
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
pub(super) fn sidebar_panel(session: &PickerSession) -> Element<'static, SessionMessage> {
    let mut content = column![].spacing(2).padding([4, 8]);

    // 位置：Home + 垃圾桶（与主程序 Places 块同序）。
    for location in session
        .sidebar()
        .locations
        .iter()
        .filter(|location| !location.kind.is_user_favorite())
    {
        content = content.push(location_item(session, location, false));
    }
    content = content.push(trash_item(session));

    // 收藏。
    let favorites = session
        .sidebar()
        .locations
        .iter()
        .filter(|location| location.kind.is_user_favorite())
        .collect::<Vec<_>>();
    if !favorites.is_empty() {
        content = content.push(section_label("收藏夹"));
        for location in favorites {
            content = content.push(location_item(session, location, true));
        }
    }

    // 网络：保存的连接，再是连着、但没保存的位置。
    let sidebar = session.sidebar();
    if !sidebar.connections.is_empty() || !sidebar.unsaved_connections.is_empty() {
        content = content.push(section_label("网络"));
        for connection in &sidebar.connections {
            content = content.push(connection_item(session, connection));
        }
        for mounted in &sidebar.unsaved_connections {
            content = content.push(unsaved_connection_item(session, mounted));
        }
    }

    // 设备。
    if !session.sidebar().devices.is_empty() {
        content = content.push(section_label("设备"));
        for device in &session.sidebar().devices {
            content = content.push(device_item(session, device));
        }
    }

    // 失败提示（挂载失败等；下次成功操作清除）。样式与确认栏的
    // 覆盖提示同源（bennu-theme error_notification_style）。
    if let Some(notice) = session.sidebar().notice.clone() {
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
