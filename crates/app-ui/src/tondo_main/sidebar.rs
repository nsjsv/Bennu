//! 侧栏：常用位置、回收站、LocalSend 和收藏的设备，收藏，智能文件夹，标签（[`tags`]），网络，设备。选中的那一项就是
//! 现在在哪；中键在新标签里开。

use std::iter;
use std::path::PathBuf;

use bennu_theme::icons::IconSymbol;
use desktop_linux::{NetworkConnectionId, NetworkNeighborhood, StorageDeviceId};
use tondo_ui::{fill, icon_button, menu_item, nav, DragOrigin, Element, MenuItem};

use super::files::folder_takes;
use super::MainShell;
use crate::app::network_neighborhood::NetworkNeighborhoodMessage;
use crate::app::transfer::{device_icon, TransferMessage};
use crate::app::FileBrowser;
use crate::model::{BrowserLocation, FileDropTarget, Message, SidebarBookmarkDropSlot};
use crate::network_connections::NetworkConnectionMessage;
use crate::view::location_icon_symbol;
use bennu_sidebar::SidebarNetworkConnectionAction;

#[path = "sidebar_tags.rs"]
mod tags;

#[derive(Clone, PartialEq)]
enum Place {
    Folder(PathBuf),
    Trash,
    /// LocalSend 窗口；下面是收藏的设备（按指纹认），点了一样开窗口，文件放上去直接发给它。
    LocalSend,
    LocalSendDevice(String),
    /// 存下的搜索（`f:` 的写法）。
    SmartFolder(String),
    Neighborhood,
    Connection(NetworkConnectionId),
    /// 连着、但没保存的网络位置（地址栏里连的、别的程序连的），按挂在哪认。
    Unsaved(PathBuf),
    Device(StorageDeviceId),
}

/// 文件放到侧栏的一项上落在哪。
enum Landing {
    Folder(PathBuf),
    Trash,
    Send(FileDropTarget),
}

/// 放到 `place` 上的文件落在哪：文件夹、回收站、发给 LocalSend；挂着的设备、网络连接是它挂在的地方，没挂上的、
/// 智能文件夹、局域网放不进。
fn landing(browser: &FileBrowser, place: &Place) -> Option<Landing> {
    match place {
        Place::Folder(path) | Place::Unsaved(path) => Some(Landing::Folder(path.clone())),
        Place::Trash => Some(Landing::Trash),
        Place::LocalSend => Some(Landing::Send(FileDropTarget::LocalSend)),
        Place::LocalSendDevice(fingerprint) => Some(Landing::Send(
            FileDropTarget::LocalSendDevice(fingerprint.clone()),
        )),
        Place::SmartFolder(_) | Place::Neighborhood => None,
        Place::Connection(id) => browser
            .network_connections
            .entry(id)
            .and_then(|connection| connection.mount_path())
            .map(|mount| Landing::Folder(mount.to_path_buf())),
        Place::Device(id) => browser
            .sidebar_devices
            .devices
            .iter()
            .find(|device| device.id == *id)
            .and_then(|device| device.mount_points.first())
            .map(|mount| Landing::Folder(mount.clone())),
    }
}

pub(super) fn sidebar(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let symbol = |symbol| shell.pictures.symbol(symbol);
    let folders = |favorite: bool| {
        browser
            .sidebar_locations
            .iter()
            .filter(move |location| location.kind.is_user_favorite() == favorite)
            .map(move |location| {
                (
                    location.display_label(),
                    symbol(location_icon_symbol(location)),
                    Some(Place::Folder(location.path.clone())),
                )
            })
    };
    let trash = (tr!("Trash"), symbol(IconSymbol::Trash), Some(Place::Trash));
    let local_send = (
        tr!("LocalSend"),
        symbol(IconSymbol::Send),
        Some(Place::LocalSend),
    );
    let favorite_devices = browser
        .user_config()
        .transfer_favorite_devices
        .iter()
        .map(|favorite| {
            (
                favorite.alias.clone(),
                symbol(device_icon(favorite.device_type.as_deref())),
                Some(Place::LocalSendDevice(favorite.fingerprint.clone())),
            )
        });
    let first = folders(false)
        .chain([trash, local_send])
        .chain(favorite_devices);
    // 收藏空着时侧栏不画它，自己拖着一个还没收藏的文件夹进了窗口才露出来，好有地方放。
    let mut sidebar = nav(here(browser))
        .section("", first)
        .section(tr!("Favorites"), folders(true))
        .inserts(
            |shell: &MainShell, origin| {
                origin == DragOrigin::ThisApp && shell.browser.own_drag_makes_favorite()
            },
            |shell: &mut MainShell, index, uris, origin| {
                let slot = SidebarBookmarkDropSlot::Insert { index };
                let target = FileDropTarget::SidebarBookmarkSlot(slot);
                shell.dispatch(Message::FilesDropped(target, uris, origin));
            },
        );
    // 一个都没有时不画这一组。
    let smart_folders = &browser.user_config().smart_folders;
    if !smart_folders.is_empty() {
        sidebar = sidebar.section(
            tr!("Smart Folders"),
            smart_folders.iter().map(|query| {
                (
                    query.clone(),
                    symbol(IconSymbol::Search),
                    Some(Place::SmartFolder(query.clone())),
                )
            }),
        );
    }
    sidebar = tags::tags(shell, sidebar);
    sidebar = network(shell, sidebar);
    sidebar = devices(shell, sidebar);
    sidebar
        .on_select(|shell: &mut MainShell, place| {
            let message = match place.expect("侧栏里的每一项都是一个地方") {
                Place::Folder(path) | Place::Unsaved(path) => Message::NavigateTo(path),
                Place::Trash => Message::TrashOpened,
                Place::LocalSend | Place::LocalSendDevice(_) => {
                    Message::Transfer(TransferMessage::LocalSendWindowRequested)
                }
                Place::SmartFolder(query) => Message::SmartFolderOpened(query),
                Place::Neighborhood => Message::NetworkNeighborhood(
                    NetworkNeighborhoodMessage::Shown(NetworkNeighborhood::whole_network()),
                ),
                Place::Connection(id) => {
                    Message::NetworkConnection(NetworkConnectionMessage::Pressed(id))
                }
                Place::Device(id) => Message::SidebarDevicePressed(id),
            };
            shell.dispatch(message);
        })
        .on_middle_press(|shell: &mut MainShell, place| {
            let pane = shell.browser.active_pane_id();
            // LocalSend、智能文件夹、局域网中键不做什么（iced 版也是）。
            let message = match place.expect("侧栏里的每一项都是一个地方") {
                Place::Folder(path) | Place::Unsaved(path) => {
                    Message::OpenDirectoryFromMiddleClick(pane, path)
                }
                Place::Trash => Message::OpenTrashInNewTab(pane),
                Place::Connection(id) => {
                    Message::NetworkConnection(NetworkConnectionMessage::MiddlePressed(pane, id))
                }
                Place::Device(id) => Message::SidebarDeviceMiddlePressed(pane, id),
                Place::LocalSend
                | Place::LocalSendDevice(_)
                | Place::SmartFolder(_)
                | Place::Neighborhood => return,
            };
            shell.dispatch(message);
        })
        .menu(|shell: &MainShell, place| menu(shell, place))
        .drop_into(
            |shell: &MainShell, place, origin| {
                let place = place.as_ref().expect("侧栏里的每一项都是一个地方");
                landing(&shell.browser, place).is_some_and(|landing| match landing {
                    Landing::Folder(folder) => folder_takes(shell, &folder, origin),
                    Landing::Trash | Landing::Send(_) => true,
                })
            },
            |shell: &mut MainShell, place, uris, origin| {
                let place = place.as_ref().expect("侧栏里的每一项都是一个地方");
                let target = match landing(&shell.browser, place).expect("放得进才接") {
                    Landing::Folder(folder) => FileDropTarget::Directory(folder),
                    Landing::Trash => FileDropTarget::Trash,
                    Landing::Send(target) => target,
                };
                shell.dispatch(Message::FilesDropped(target, uris, origin));
            },
        )
        .width(fill())
        .into()
}

/// 网络：小标题右边加一个连接，局域网，存下的连接，连着但没存的。一个连接都没有、读不出连着没有时下面一行灰字。
fn network(
    shell: &MainShell,
    sidebar: tondo_ui::Nav<MainShell, Option<Place>>,
) -> tondo_ui::Nav<MainShell, Option<Place>> {
    let browser = &shell.browser;
    let symbol = |symbol| shell.pictures.symbol(symbol);
    let connections = &browser.network_connections;
    let neighborhood = (
        tr!("Local Network"),
        symbol(IconSymbol::Network),
        Some(Place::Neighborhood),
    );
    let saved = connections.entries.iter().map(|connection| {
        (
            connection.label(),
            symbol(IconSymbol::Link),
            Some(Place::Connection(connection.id().clone())),
        )
    });
    let unsaved = connections.unsaved.iter().map(|mounted| {
        (
            mounted.label.clone(),
            symbol(IconSymbol::Link),
            Some(Place::Unsaved(mounted.path.clone())),
        )
    });
    let add = icon_button(symbol(IconSymbol::Plus)).on_press(|shell: &mut MainShell| {
        shell.dispatch(Message::NetworkConnection(
            NetworkConnectionMessage::AddRequested,
        ));
    });
    let sidebar = sidebar
        .section(
            tr!("Network"),
            iter::once(neighborhood).chain(saved).chain(unsaved),
        )
        .section_action(add);
    if connections.entries.is_empty() && connections.unsaved.is_empty() {
        sidebar.section_note(tr!("No saved connections"))
    } else if connections.unavailable.is_some() {
        sidebar.section_note(tr!("Network status unavailable"))
    } else {
        sidebar
    }
}

/// 设备：没有设备、也不在读、也没有读不出的时候不画这一组；读不出来、还在读（一个都还没读到）时下面一行灰字。
fn devices(
    shell: &MainShell,
    sidebar: tondo_ui::Nav<MainShell, Option<Place>>,
) -> tondo_ui::Nav<MainShell, Option<Place>> {
    let found = &shell.browser.sidebar_devices;
    if found.devices.is_empty() && found.provider_failures.is_empty() && !found.is_loading() {
        return sidebar;
    }
    let sidebar = sidebar.section(
        tr!("Devices"),
        found.devices.iter().map(|device| {
            let icon = match device.locked {
                true => IconSymbol::Lock,
                false => IconSymbol::HardDrive,
            };
            (
                device.label.clone(),
                shell.pictures.symbol(icon),
                Some(Place::Device(device.id.clone())),
            )
        }),
    );
    match device_failure(&found.provider_failures) {
        Some(failure) => sidebar.section_note(failure),
        None if found.devices.is_empty() && found.is_loading() => {
            sidebar.section_note(tr!("Loading devices..."))
        }
        None => sidebar,
    }
}

fn device_failure(failures: &[desktop_linux::StorageDeviceProviderFailure]) -> Option<String> {
    match failures {
        [] => None,
        [failure] => Some(match failure.provider {
            desktop_linux::StorageDeviceProvider::Udisks => tr!("UDisks devices unavailable"),
            desktop_linux::StorageDeviceProvider::Gvfs => tr!("GVfs devices unavailable"),
        }),
        _ => Some(tr!("Some device providers unavailable")),
    }
}

/// 在一项上按右键：收藏的能拿掉，设备能挂载、卸载、推出，存下的网络连接能连、断开、改、删（这两样照设置里摆的），
/// 智能文件夹能拿掉，连着没存的能断开、存下来。别的没有菜单。
fn menu(shell: &MainShell, place: &Option<Place>) -> Vec<MenuItem<MainShell>> {
    let browser = &shell.browser;
    let menus = &browser.user_config().context_menus;
    let item = |label: String, symbol: IconSymbol, message: Message| {
        menu_item(label)
            .icon(shell.pictures.symbol(symbol))
            .on_press(move |shell: &mut MainShell| shell.dispatch(message.clone()))
    };
    match place {
        Some(Place::Folder(path))
            if browser
                .sidebar_locations
                .iter()
                .any(|location| location.path == *path && location.kind.is_user_favorite()) =>
        {
            menus
                .sidebar_bookmark_items()
                .into_iter()
                .map(|entry| {
                    item(
                        entry.label(),
                        IconSymbol::Trash,
                        Message::SidebarBookmarkDeleteRequested(path.clone()),
                    )
                })
                .collect()
        }
        Some(Place::Device(id)) => {
            // 按下右键和菜单画出来之间设备可能刚被拔掉。
            let Some(device) = browser
                .sidebar_devices
                .devices
                .iter()
                .find(|device| device.id == *id)
            else {
                return Vec::new();
            };
            menus
                .sidebar_device_items(device.available_actions())
                .into_iter()
                .map(|action| {
                    item(
                        action.label(device),
                        IconSymbol::HardDrive,
                        Message::SidebarDeviceActionSelected(id.clone(), action),
                    )
                })
                .collect()
        }
        Some(Place::Connection(id)) => {
            // 按下右键和菜单画出来之间连接可能刚被删掉。
            let Some(connection) = browser.network_connections.entry(id) else {
                return Vec::new();
            };
            menus
                .network_connection_items(connection.available_actions())
                .into_iter()
                .map(|action| {
                    let symbol = match action {
                        SidebarNetworkConnectionAction::Connect => IconSymbol::Link,
                        SidebarNetworkConnectionAction::Disconnect => IconSymbol::Close,
                        SidebarNetworkConnectionAction::Edit => IconSymbol::Pencil,
                        SidebarNetworkConnectionAction::Remove => IconSymbol::Trash,
                    };
                    item(
                        action.label(),
                        symbol,
                        Message::NetworkConnection(NetworkConnectionMessage::ActionSelected(
                            id.clone(),
                            action,
                        )),
                    )
                })
                .collect()
        }
        Some(Place::Unsaved(path)) => {
            // 同上：可能刚断开。
            let Some(mounted) = browser
                .network_connections
                .unsaved
                .iter()
                .find(|mounted| mounted.path == *path)
            else {
                return Vec::new();
            };
            vec![
                item(
                    tr!("Disconnect"),
                    IconSymbol::Close,
                    Message::NetworkConnection(
                        NetworkConnectionMessage::UnsavedDisconnectRequested(
                            mounted.location.clone(),
                        ),
                    ),
                ),
                item(
                    tr!("Save to Network"),
                    IconSymbol::Bookmark,
                    Message::NetworkConnection(NetworkConnectionMessage::UnsavedSaveRequested(
                        mounted.clone(),
                    )),
                ),
            ]
        }
        Some(Place::SmartFolder(query)) => vec![item(
            tr!("Remove"),
            IconSymbol::Trash,
            Message::SmartFolderRemoved(query.clone()),
        )],
        Some(
            Place::Folder(_)
            | Place::Trash
            | Place::LocalSend
            | Place::LocalSendDevice(_)
            | Place::Neighborhood,
        )
        | None => Vec::new(),
    }
}

/// 现在在哪：侧栏里没有这一处（别的文件夹、搜索结果、网络位置）时哪一项都不亮。
fn here(browser: &FileBrowser) -> Option<Place> {
    if let Some(device) = browser
        .sidebar_devices
        .devices
        .iter()
        .find(|device| browser.sidebar_device_is_selected(&device.id))
    {
        return Some(Place::Device(device.id.clone()));
    }
    let connections = &browser.network_connections;
    if let Some(connection) = connections
        .entries
        .iter()
        .find(|connection| browser.network_connection_is_selected(connection.id()))
    {
        return Some(Place::Connection(connection.id().clone()));
    }
    let directory = browser.tab().current_directory();
    if let Some(mounted) = connections
        .unsaved
        .iter()
        .find(|mounted| directory.is_some_and(|directory| directory.starts_with(&mounted.path)))
    {
        return Some(Place::Unsaved(mounted.path.clone()));
    }
    match &browser.tab().location {
        BrowserLocation::Directory(directory) => Some(Place::Folder(directory.clone())),
        BrowserLocation::Trash => Some(Place::Trash),
        BrowserLocation::Network(_) => Some(Place::Neighborhood),
        BrowserLocation::Search(_) | BrowserLocation::Administrator(_) => None,
    }
}
