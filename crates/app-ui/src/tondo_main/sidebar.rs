//! 侧栏：常用位置和回收站，收藏，设备。选中的那一项就是现在在哪；中键在新标签里开。

use std::iter;
use std::path::PathBuf;

use bennu_theme::icons::IconSymbol;
use desktop_linux::StorageDeviceId;
use tondo_ui::{fill, menu_item, nav, DragOrigin, Element, MenuItem};

use super::files::folder_takes;
use super::MainShell;
use crate::app::FileBrowser;
use crate::model::{BrowserLocation, FileDropTarget, Message, SidebarBookmarkDropSlot};
use crate::view::location_icon_symbol;

#[derive(Clone, PartialEq)]
enum Place {
    Folder(PathBuf),
    Trash,
    Device(StorageDeviceId),
}

/// 文件放到侧栏的一项上落在哪。
enum Landing {
    Folder(PathBuf),
    Trash,
}

/// 放到 `place` 上的文件落在哪：文件夹、回收站；挂着的设备是它挂在的地方，没挂上的放不进。
fn landing(browser: &FileBrowser, place: &Place) -> Option<Landing> {
    match place {
        Place::Folder(path) => Some(Landing::Folder(path.clone())),
        Place::Trash => Some(Landing::Trash),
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
    // 收藏空着时侧栏不画它，自己拖着一个还没收藏的文件夹进了窗口才露出来，好有地方放。
    let mut sidebar = nav(here(browser))
        .section("", folders(false).chain(iter::once(trash)))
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
    let devices = &browser.sidebar_devices.devices;
    if !devices.is_empty() {
        sidebar = sidebar.section(
            tr!("Devices"),
            devices.iter().map(|device| {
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
    sidebar
        .on_select(|shell: &mut MainShell, place| {
            let message = match place.expect("侧栏里的每一项都是一个地方") {
                Place::Folder(path) => Message::NavigateTo(path),
                Place::Trash => Message::TrashOpened,
                Place::Device(id) => Message::SidebarDevicePressed(id),
            };
            shell.dispatch(message);
        })
        .on_middle_press(|shell: &mut MainShell, place| {
            let pane = shell.browser.active_pane_id();
            let message = match place.expect("侧栏里的每一项都是一个地方") {
                Place::Folder(path) => Message::OpenDirectoryFromMiddleClick(pane, path),
                Place::Trash => Message::OpenTrashInNewTab(pane),
                Place::Device(id) => Message::SidebarDeviceMiddlePressed(pane, id),
            };
            shell.dispatch(message);
        })
        .menu(|shell: &MainShell, place| menu(shell, place))
        .drop_into(
            |shell: &MainShell, place, origin| {
                let place = place.as_ref().expect("侧栏里的每一项都是一个地方");
                landing(&shell.browser, place).is_some_and(|landing| match landing {
                    Landing::Folder(folder) => folder_takes(shell, &folder, origin),
                    Landing::Trash => true,
                })
            },
            |shell: &mut MainShell, place, uris, origin| {
                let place = place.as_ref().expect("侧栏里的每一项都是一个地方");
                let target = match landing(&shell.browser, place).expect("放得进才接") {
                    Landing::Folder(folder) => FileDropTarget::Directory(folder),
                    Landing::Trash => FileDropTarget::Trash,
                };
                shell.dispatch(Message::FilesDropped(target, uris, origin));
            },
        )
        .width(fill())
        .into()
}

/// 在一项上按右键：收藏的能拿掉，设备能挂载、卸载、推出（照设置里摆的）。别的没有菜单。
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
        Some(Place::Folder(_) | Place::Trash) | None => Vec::new(),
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
    match &browser.tab().location {
        BrowserLocation::Directory(directory) => Some(Place::Folder(directory.clone())),
        BrowserLocation::Trash => Some(Place::Trash),
        BrowserLocation::Search(_)
        | BrowserLocation::Network(_)
        | BrowserLocation::Administrator(_) => None,
    }
}
