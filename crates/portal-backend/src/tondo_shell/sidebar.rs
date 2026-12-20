//! 左侧栏：常用位置、回收站、从手机接收，收藏，开着的 Bennu 窗口里的文件夹，智能文件夹，标签，网络，设备。和主程序
//! 侧栏同序；选中的那一项就是现在在哪。数据和条目模型来自 `bennu-sidebar`，会话读来放在 `session.sidebar()`。

use std::path::PathBuf;

use bennu_localization::tr;
use bennu_sidebar::entries::selected_sidebar_device;
use bennu_sidebar::{tag_tree_rows, SidebarLocation, SidebarLocationKind, TagFold};
use bennu_theme::icons::IconSymbol;
use bennu_ui_types::window;
use desktop_linux::{NetworkConnectionId, StorageDeviceId};
use file_search::TagFilter;
use tondo_ui::{fill, menu_item, nav, Element, MenuItem};

use super::PortalShell;
use crate::picker_session::phone_receive::PhoneReceiveMessage;
use crate::picker_session::sidebar_searches::tag_row_filter;
use crate::picker_session::{PickerLocation, PickerSession, SearchSpec, SessionMessage};

/// 侧栏的一项是哪个地方。
#[derive(Clone, Debug, PartialEq)]
enum Place {
    Folder(PathBuf),
    Trash,
    PhoneReceive,
    SmartFolder(String),
    /// 标签树的一行：带着这一支标签的，`key` 认展开收起。
    Tag {
        filter: TagFilter,
        key: String,
    },
    Device(StorageDeviceId),
    Connection(NetworkConnectionId),
}

/// 位置行的图标，和主程序侧栏同一张表。
fn location_symbol(location: &SidebarLocation) -> IconSymbol {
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

pub(super) fn sidebar(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Element<PortalShell> {
    let sidebar = session.sidebar();
    let symbol = |symbol| shell.pictures.symbol(symbol);
    let folders = |favorite: bool| {
        sidebar
            .locations
            .iter()
            .filter(move |location| location.kind.is_user_favorite() == favorite)
            .map(move |location| {
                (
                    location.display_label(),
                    symbol(location_symbol(location)),
                    Some(Place::Folder(location.path.clone())),
                )
            })
    };
    let mut places: Vec<_> = folders(false).collect();
    places.push((tr!("Trash"), symbol(IconSymbol::Trash), Some(Place::Trash)));
    if session.offers_phone_receive() {
        places.push((
            tr!("Receive from Phone"),
            symbol(IconSymbol::Smartphone),
            Some(Place::PhoneReceive),
        ));
    }
    let mut rail = nav(here(session)).section("", places);
    let favorites: Vec<_> = folders(true).collect();
    if !favorites.is_empty() {
        rail = rail.section(tr!("Favorites"), favorites);
    }
    if !sidebar.bennu_folders.is_empty() {
        rail = rail.section(
            tr!("Open in Bennu"),
            sidebar.bennu_folders.iter().map(|folder| {
                let name = folder.file_name().map_or_else(
                    || folder.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                (
                    name,
                    symbol(IconSymbol::FolderOpen),
                    Some(Place::Folder(folder.clone())),
                )
            }),
        );
    }
    if !sidebar.smart_folders.is_empty() {
        rail = rail.section(
            tr!("Smart Folders"),
            sidebar.smart_folders.iter().map(|query| {
                (
                    query.clone(),
                    symbol(IconSymbol::Search),
                    Some(Place::SmartFolder(query.clone())),
                )
            }),
        );
    }
    if !sidebar.tags.is_empty() {
        rail = rail.section(
            tr!("Tags"),
            tag_tree_rows(&sidebar.tags, None, &sidebar.unfolded_tags)
                .into_iter()
                .map(|tree_row| {
                    // 下层用缩进表示：侧栏项只有一行字。
                    let label = format!("{}{}", "    ".repeat(tree_row.depth), tree_row.label);
                    let place = Place::Tag {
                        filter: tag_row_filter(&tree_row),
                        key: tree_row.key.clone(),
                    };
                    (label, symbol(IconSymbol::Tag), Some(place))
                }),
        );
    }
    if !sidebar.connections.is_empty() || !sidebar.unsaved_connections.is_empty() {
        let saved = sidebar.connections.iter().map(|connection| {
            (
                connection.label(),
                symbol(IconSymbol::Link),
                Some(Place::Connection(connection.id().clone())),
            )
        });
        let unsaved = sidebar.unsaved_connections.iter().map(|mounted| {
            (
                mounted.label.clone(),
                symbol(IconSymbol::Link),
                Some(Place::Folder(mounted.path.clone())),
            )
        });
        rail = rail.section(tr!("Network"), saved.chain(unsaved));
    }
    if !sidebar.devices.is_empty() {
        rail = rail.section(
            tr!("Devices"),
            sidebar.devices.iter().map(|device| {
                let icon = match device.locked {
                    true => IconSymbol::Lock,
                    false => IconSymbol::HardDrive,
                };
                (
                    device.label.clone(),
                    symbol(icon),
                    Some(Place::Device(device.id.clone())),
                )
            }),
        );
    }
    rail.on_select(move |shell: &mut PortalShell, place| {
        let message = match place.expect("侧栏里的每一项都是一个地方") {
            Place::Folder(path) => SessionMessage::SidebarLocationPressed { path },
            Place::Trash => SessionMessage::SidebarTrashPressed,
            Place::PhoneReceive => SessionMessage::PhoneReceive(PhoneReceiveMessage::Requested),
            Place::SmartFolder(query) => SessionMessage::SidebarSmartFolderPressed { query },
            Place::Tag { filter, .. } => SessionMessage::SidebarTagPressed { filter },
            Place::Device(id) => SessionMessage::SidebarDevicePressed { id },
            Place::Connection(id) => SessionMessage::SidebarConnectionPressed { id },
        };
        shell.session_message(portal, message);
    })
    .menu(move |shell: &PortalShell, place| tag_menu(shell, portal, place))
    .width(fill())
    .into()
}

/// 标签行的右键菜单：有下层的能展开、收起。别的行没有菜单。
fn tag_menu(
    shell: &PortalShell,
    portal: window::Id,
    place: &Option<Place>,
) -> Vec<MenuItem<PortalShell>> {
    let Some(Place::Tag { key, .. }) = place else {
        return Vec::new();
    };
    let Some(session) = shell.daemon.windows.get(&portal) else {
        return Vec::new();
    };
    let sidebar = session.sidebar();
    let fold = tag_tree_rows(&sidebar.tags, None, &sidebar.unfolded_tags)
        .into_iter()
        .find(|row| row.key == *key)
        .map(|row| row.fold);
    let label = match fold {
        Some(TagFold::Folded) => tr!("Expand"),
        Some(TagFold::Unfolded) => tr!("Collapse"),
        Some(TagFold::Leaf) | None => return Vec::new(),
    };
    let key = key.clone();
    vec![menu_item(label).on_press(move |shell: &mut PortalShell| {
        shell.session_message(
            portal,
            SessionMessage::SidebarTagFoldToggled { key: key.clone() },
        );
    })]
}

/// 现在在哪：侧栏里没有这一处（别的文件夹、搜索框的搜索）时哪一项都不亮。
fn here(session: &PickerSession) -> Option<Place> {
    let sidebar = session.sidebar();
    if session.phone_receive().is_some() {
        return Some(Place::PhoneReceive);
    }
    match session.location() {
        PickerLocation::Trash => return Some(Place::Trash),
        PickerLocation::Search(SearchSpec::SmartFolder(query)) => {
            return Some(Place::SmartFolder(query.clone()))
        }
        PickerLocation::Search(SearchSpec::Tag(filter)) => {
            let key = tag_tree_rows(&sidebar.tags, None, &sidebar.unfolded_tags)
                .into_iter()
                .find(|row| tag_row_filter(row) == *filter)
                .map(|row| row.key)?;
            return Some(Place::Tag {
                filter: filter.clone(),
                key,
            });
        }
        PickerLocation::Directory(_) | PickerLocation::Search(_) => {}
    }
    let directory = session.target_directory()?;
    if let Some(device) = selected_sidebar_device(&sidebar.devices, directory) {
        return Some(Place::Device(device.id.clone()));
    }
    if let Some(connection) = sidebar.connections.iter().find(|connection| {
        connection
            .mount_path()
            .is_some_and(|mount| directory.starts_with(mount))
    }) {
        return Some(Place::Connection(connection.id().clone()));
    }
    let listed = sidebar
        .locations
        .iter()
        .map(|location| &location.path)
        .chain(&sidebar.bennu_folders)
        .chain(
            sidebar
                .unsaved_connections
                .iter()
                .map(|mounted| &mounted.path),
        )
        .any(|path| path == directory);
    listed.then(|| Place::Folder(directory.to_path_buf()))
}
