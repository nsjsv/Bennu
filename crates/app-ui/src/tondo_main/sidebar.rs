//! 侧栏：常用位置和回收站，收藏，设备。选中的那一项就是现在在哪。

use std::iter;
use std::path::PathBuf;

use bennu_theme::icons::IconSymbol;
use desktop_linux::StorageDeviceId;
use tondo_ui::{fill, nav, Element};

use super::MainShell;
use crate::app::FileBrowser;
use crate::model::{BrowserLocation, Message};
use crate::view::location_icon_symbol;

#[derive(Clone, PartialEq)]
enum Place {
    Folder(PathBuf),
    Trash,
    Device(StorageDeviceId),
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
    let mut sidebar = nav(here(browser)).section("", folders(false).chain(iter::once(trash)));
    if browser
        .sidebar_locations
        .iter()
        .any(|location| location.kind.is_user_favorite())
    {
        sidebar = sidebar.section(tr!("Favorites"), folders(true));
    }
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
        .width(fill())
        .into()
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
