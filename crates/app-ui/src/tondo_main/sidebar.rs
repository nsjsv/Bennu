//! 侧栏：常用位置、回收站、LocalSend 和收藏的设备，收藏，智能文件夹，标签（[`tags`]），网络，设备。选中的那一项就是
//! 现在在哪；中键在新标签里开；组和组里的项都能拖着换先后。没挂上的设备、没连上的网络连接画得淡，停在上面说现在怎么样。

use std::iter;
use std::path::PathBuf;

use bennu_preview::entry_icons::EntryIcon;
use bennu_theme::icons::IconSymbol;
use desktop_linux::{NetworkConnectionId, NetworkNeighborhood, StorageDeviceId};
use file_search::TagFilter;
use tondo::{Dropped, TransferKinds};
use tondo_ui::{
    fill, icon_button, menu_item, nav, nav_entry, nav_sizes, tooltip, DragOrigin, Element,
    MenuItem, Nav, NavEntry, Presence,
};

use super::files::folder_takes;
use super::MainShell;
use crate::app::network_neighborhood::NetworkNeighborhoodMessage;
use crate::app::tags::{TagMessage, TagSurface};
use crate::app::transfer::{device_icon, TransferMessage};
use crate::app::{FileBrowser, SidebarArrangement};
use crate::model::search::TagsView;
use crate::model::{BrowserLocation, FileDropTarget, Message, SidebarBookmarkDropSlot};
use crate::network_connections::NetworkConnectionMessage;
use crate::view::location_icon_symbol;
use bennu_sidebar::{
    SidebarDeviceEntry, SidebarNetworkConnectionAction, SidebarSection, TRASH_KEY,
};

#[path = "sidebar_tag_column.rs"]
mod tag_column;
#[path = "sidebar_tags.rs"]
mod tags;

pub(super) use tag_column::{tag_column, WIDTH as TAG_COLUMN_WIDTH};

#[derive(Clone, PartialEq)]
enum Place {
    Folder(PathBuf),
    Trash,
    /// LocalSend 窗口；下面是收藏的设备（按指纹认），点了一样开窗口，文件放上去直接发给它。
    LocalSend,
    LocalSendDevice(String),
    /// 存下的搜索（`f:` 的写法）。
    SmartFolder(String),
    /// 标签树的一行：按 `filter` 找，`key` 是它的比较写法。
    Tag {
        filter: TagFilter,
        key: String,
    },
    /// 列着全部标签的那一页。
    AllTags,
    Neighborhood,
    Connection(NetworkConnectionId),
    /// 连着、但没保存的网络位置（地址栏里连的、别的程序连的），按挂在哪认。
    Unsaved(PathBuf),
    /// `key` 是记先后用的（[`SidebarDeviceEntry::order_key`]）。
    Device {
        id: StorageDeviceId,
        key: String,
    },
}

type Side = Nav<MainShell, Option<Place>>;
type Entry = NavEntry<MainShell, Option<Place>>;

/// 记先后时认得出这一项的键，同一组里不重。
fn key(place: &Place) -> String {
    match place {
        Place::Folder(path) | Place::Unsaved(path) => path.to_string_lossy().into_owned(),
        Place::Trash => TRASH_KEY.to_owned(),
        Place::LocalSend => "local-send".to_owned(),
        Place::LocalSendDevice(fingerprint) => format!("local-send:{fingerprint}"),
        Place::SmartFolder(query) => query.clone(),
        Place::Tag { key, .. } | Place::Device { key, .. } => key.clone(),
        Place::AllTags => "all-tags".to_owned(),
        Place::Neighborhood => "neighborhood".to_owned(),
        Place::Connection(id) => id.as_str().to_owned(),
    }
}

/// `section` 组的几项照用户拖成的先后排。
fn arranged<E>(
    browser: &FileBrowser,
    section: SidebarSection,
    entries: impl IntoIterator<Item = (Place, E)>,
) -> Vec<E> {
    let keyed = entries
        .into_iter()
        .map(|(place, entry)| (key(&place), entry))
        .collect();
    let order = &browser.user_config().sidebar_order;
    order
        .entries(section, keyed, |(key, _)| key)
        .into_iter()
        .map(|(_, entry)| entry)
        .collect()
}

/// 放到 `place` 上的文件落在哪：文件夹、回收站、发给 LocalSend、打上标签；挂着的设备、网络连接是它挂在的地方，没挂上的、
/// 智能文件夹、局域网放不进。
fn landing(browser: &FileBrowser, place: &Place) -> Option<FileDropTarget> {
    match place {
        Place::Folder(path) | Place::Unsaved(path) => Some(FileDropTarget::Directory(path.clone())),
        Place::Trash => Some(FileDropTarget::Trash),
        Place::LocalSend => Some(FileDropTarget::LocalSend),
        Place::LocalSendDevice(fingerprint) => {
            Some(FileDropTarget::LocalSendDevice(fingerprint.clone()))
        }
        Place::Tag { filter, .. } => Some(tags::dropped_onto(browser, filter)),
        Place::SmartFolder(_) | Place::AllTags | Place::Neighborhood => None,
        Place::Connection(id) => browser
            .network_connections
            .entry(id)
            .and_then(|connection| connection.mount_path())
            .map(|mount| FileDropTarget::Directory(mount.to_path_buf())),
        Place::Device { id, .. } => browser
            .sidebar_devices
            .devices
            .iter()
            .find(|device| device.id == *id)
            .and_then(|device| device.mount_points.first())
            .map(|mount| FileDropTarget::Directory(mount.clone())),
    }
}

/// 这一组现在画不画：智能文件夹、设备一个都没有时不画。
fn is_shown(browser: &FileBrowser, section: SidebarSection) -> bool {
    match section {
        SidebarSection::Places
        | SidebarSection::Favorites
        | SidebarSection::Tags
        | SidebarSection::Network => true,
        SidebarSection::SmartFolders => !browser.user_config().smart_folders.is_empty(),
        SidebarSection::Devices => {
            let found = &browser.sidebar_devices;
            !found.devices.is_empty() || !found.provider_failures.is_empty() || found.is_loading()
        }
    }
}

pub(super) fn sidebar(shell: &MainShell) -> Element<MainShell> {
    let browser = &shell.browser;
    let mut shown = browser.user_config().sidebar_order.sections();
    shown.retain(|section| is_shown(browser, *section));
    let mut sidebar = nav(here(browser));
    for section in &shown {
        sidebar = match section {
            SidebarSection::Places => places(shell, sidebar),
            SidebarSection::Favorites => favorites(shell, sidebar),
            SidebarSection::SmartFolders => smart_folders(shell, sidebar),
            SidebarSection::Tags => tags::tags(shell, sidebar),
            SidebarSection::Network => network(shell, sidebar),
            SidebarSection::Devices => devices(shell, sidebar),
        };
    }
    let of_index = shown.clone();
    sidebar
        .on_arrange_sections(move |shell: &mut MainShell, order| {
            let order = order.into_iter().map(|index| shown[index]).collect();
            shell.dispatch(Message::SidebarArranged(SidebarArrangement::Sections(
                order,
            )));
        })
        .on_arrange(move |shell: &mut MainShell, index, places| {
            let arrangement = arrangement(of_index[index], places);
            shell.dispatch(Message::SidebarArranged(arrangement));
        })
        .on_select(|shell: &mut MainShell, place| {
            let message = match place.expect("侧栏里的每一项都是一个地方") {
                Place::Folder(path) | Place::Unsaved(path) => Message::NavigateTo(path),
                Place::Trash => Message::TrashOpened,
                Place::LocalSend | Place::LocalSendDevice(_) => {
                    Message::Transfer(TransferMessage::LocalSendWindowRequested)
                }
                Place::SmartFolder(query) => Message::SmartFolderOpened(query),
                Place::Tag { filter, .. } => Message::Tags(TagMessage::SidebarTagOpened(filter)),
                Place::AllTags => Message::Tags(TagMessage::AllTagsOpened),
                Place::Neighborhood => Message::NetworkNeighborhood(
                    NetworkNeighborhoodMessage::Shown(NetworkNeighborhood::whole_network()),
                ),
                Place::Connection(id) => {
                    Message::NetworkConnection(NetworkConnectionMessage::Pressed(id))
                }
                Place::Device { id, .. } => Message::SidebarDevicePressed(id),
            };
            shell.dispatch(message);
        })
        .on_middle_press(|shell: &mut MainShell, place| {
            let pane = shell.browser.active_pane_id();
            // LocalSend、智能文件夹、局域网中键不做什么。
            let message = match place.expect("侧栏里的每一项都是一个地方") {
                Place::Folder(path) | Place::Unsaved(path) => {
                    Message::OpenDirectoryFromMiddleClick(pane, path)
                }
                Place::Trash => Message::OpenTrashInNewTab(pane),
                Place::Connection(id) => {
                    Message::NetworkConnection(NetworkConnectionMessage::MiddlePressed(pane, id))
                }
                Place::Device { id, .. } => Message::SidebarDeviceMiddlePressed(pane, id),
                Place::Tag { filter, .. } => {
                    Message::Tags(TagMessage::SidebarTagOpenedInNewTab(filter))
                }
                Place::AllTags => Message::Tags(TagMessage::AllTagsOpenedInNewTab),
                Place::LocalSend
                | Place::LocalSendDevice(_)
                | Place::SmartFolder(_)
                | Place::Neighborhood => return,
            };
            shell.dispatch(message);
        })
        .menu(|shell: &MainShell, place| menu(shell, place))
        .drop_into(takes, dropped)
        .width(fill())
        .into()
}

/// 拖着的东西 `place` 收哪几种。
fn takes(shell: &MainShell, place: &Option<Place>, origin: DragOrigin) -> TransferKinds {
    let place = place.as_ref().expect("侧栏里的每一项都是一个地方");
    match landing(&shell.browser, place) {
        Some(FileDropTarget::Directory(folder)) => folder_takes(shell, folder, origin),
        Some(target) => target.takes(origin),
        None => TransferKinds::NONE,
    }
}

fn dropped(shell: &mut MainShell, place: &Option<Place>, content: Dropped, origin: DragOrigin) {
    let place = place.as_ref().expect("侧栏里的每一项都是一个地方");
    let target = landing(&shell.browser, place).expect("放得进才接");
    shell.dispatch(Message::Dropped(target, content, origin));
}

/// 松手时 `section` 组并排的几项换成了 `places` 的先后。
fn arrangement(section: SidebarSection, places: Vec<Option<Place>>) -> SidebarArrangement {
    let places = places.into_iter().flatten();
    match section {
        SidebarSection::Favorites => SidebarArrangement::Favorites(
            places
                .map(|place| match place {
                    Place::Folder(path) => path,
                    other => unreachable!("收藏里都是文件夹：{}", key(&other)),
                })
                .collect(),
        ),
        SidebarSection::SmartFolders => {
            SidebarArrangement::SmartFolders(places.map(|place| key(&place)).collect())
        }
        SidebarSection::Places
        | SidebarSection::Tags
        | SidebarSection::Network
        | SidebarSection::Devices => {
            SidebarArrangement::Entries(section, places.map(|place| key(&place)).collect())
        }
    }
}

/// 一项：`place` 既是它的值，也拿来认它排在哪。
fn entry(shell: &MainShell, label: String, symbol: IconSymbol, place: Place) -> (Place, Entry) {
    let icon = shell.pictures.symbol(symbol);
    (place.clone(), nav_entry(label, icon, Some(place)))
}

/// 常用位置里的文件夹：`favorite` 是收藏的，否则是主目录、下载这些。收藏的设了样式就照样式画；主目录这些有自己的
/// 图标，不换。
fn folders(shell: &MainShell, favorite: bool) -> impl Iterator<Item = (Place, Entry)> + '_ {
    let locations = shell.browser.sidebar_locations.iter();
    locations
        .filter(move |location| location.kind.is_user_favorite() == favorite)
        .map(move |location| {
            let symbol = location_icon_symbol(location);
            let place = Place::Folder(location.path.clone());
            let (place, entry) = entry(shell, location.display_label(), symbol, place);
            let style = shell.browser.folder_styles.get(&location.path);
            let entry = match style.filter(|_| favorite) {
                Some(style) => entry.picture(shell.pictures.styled_entry_icon(
                    EntryIcon::Monochrome(symbol),
                    Some(style),
                    shell.browser.is_dark(),
                    nav_sizes::ICON,
                )),
                None => entry,
            };
            (place, entry)
        })
}

/// 接着画 `section` 这一组，点小标题收起、展开。
fn titled(
    shell: &MainShell,
    sidebar: Side,
    section: SidebarSection,
    caption: String,
    entries: impl IntoIterator<Item = Entry>,
) -> Side {
    let folded = shell.browser.user_config().sidebar_folded.contains(section);
    sidebar
        .section(caption, entries)
        .section_folds(!folded, move |shell: &mut MainShell| {
            shell.dispatch(Message::SidebarSectionFoldToggled(section));
        })
}

fn places(shell: &MainShell, sidebar: Side) -> Side {
    let browser = &shell.browser;
    let trash = entry(shell, tr!("Trash"), IconSymbol::Trash, Place::Trash);
    let all = folders(shell, false)
        .chain([trash])
        .map(|(place, entry)| (place, vec![entry]))
        .chain([(Place::LocalSend, local_send(shell))]);
    let all = arranged(browser, SidebarSection::Places, all);
    sidebar.section("", all.into_iter().flatten())
}

/// LocalSend 和它下面一层收藏的设备：右边的箭头收起、展开，没有列着的设备时没有箭头。
fn local_send(shell: &MainShell) -> Vec<Entry> {
    let config = shell.browser.user_config();
    let favorites = config.transfer_favorite_devices.iter();
    let listed: Vec<(Place, Entry)> = favorites
        .filter(|favorite| !favorite.hidden_in_sidebar)
        .map(|favorite| {
            let (place, entry) = entry(
                shell,
                favorite.alias.clone(),
                device_icon(favorite.device_type.as_deref()),
                Place::LocalSendDevice(favorite.fingerprint.clone()),
            );
            (place, entry.depth(1))
        })
        .collect();
    let (_, own) = entry(shell, tr!("LocalSend"), IconSymbol::Send, Place::LocalSend);
    if listed.is_empty() {
        return vec![own];
    }
    let folded = config.sidebar_local_send_folded;
    let below = match folded {
        true => Vec::new(),
        false => arranged(&shell.browser, SidebarSection::Places, listed),
    };
    let own = own.folds(!folded, |shell: &mut MainShell| {
        shell.dispatch(Message::Transfer(
            TransferMessage::SidebarDevicesFoldToggled,
        ));
    });
    iter::once(own).chain(below).collect()
}

/// 收藏空着时侧栏不画它，自己拖着一个还没收藏的文件夹进了窗口才露出来，好有地方放。
fn favorites(shell: &MainShell, sidebar: Side) -> Side {
    let entries = folders(shell, true).map(|(_, entry)| entry);
    let section = SidebarSection::Favorites;
    titled(shell, sidebar, section, tr!("Favorites"), entries).inserts(
        |shell: &MainShell, origin| {
            origin == DragOrigin::ThisApp && shell.browser.own_drag_makes_favorite()
        },
        |shell: &mut MainShell, index, content, origin| {
            let slot = SidebarBookmarkDropSlot::Insert { index };
            let target = FileDropTarget::SidebarBookmarkSlot(slot);
            shell.dispatch(Message::Dropped(target, content, origin));
        },
    )
}

fn smart_folders(shell: &MainShell, sidebar: Side) -> Side {
    let queries = shell.browser.user_config().smart_folders.iter();
    let entries = queries.map(|query| {
        let place = Place::SmartFolder(query.clone());
        entry(shell, query.clone(), IconSymbol::Search, place).1
    });
    let section = SidebarSection::SmartFolders;
    titled(shell, sidebar, section, tr!("Smart Folders"), entries)
}

/// 会挂上、卸下的一项（设备、网络连接）现在怎么样：正在弄的转圈，没挂上的画淡；停在上面说名字和 `status`。
fn with_status(entry: Entry, label: &str, status: String, mounted: bool, pending: bool) -> Entry {
    let (presence, status) = match (pending, mounted) {
        (true, _) => (Presence::Busy, tr!("Working...")),
        (false, true) => (Presence::Here, status),
        (false, false) => (Presence::Away, status),
    };
    entry.presence(presence).hint(format!("{label} · {status}"))
}

/// 网络：小标题右边加一个连接，局域网，存下的连接，连着但没存的。一个连接都没有、读不出连着没有时下面一行灰字。
fn network(shell: &MainShell, sidebar: Side) -> Side {
    let browser = &shell.browser;
    let connections = &browser.network_connections;
    let neighborhood = entry(
        shell,
        tr!("Local Network"),
        IconSymbol::Network,
        Place::Neighborhood,
    );
    let saved = connections.entries.iter().map(|connection| {
        let (id, label) = (connection.id(), connection.label());
        let place = Place::Connection(id.clone());
        let (place, entry) = entry(shell, label.clone(), IconSymbol::Link, place);
        let entry = with_status(
            entry,
            &label,
            connection.status_text(),
            connection.mount_path().is_some(),
            connections.pending_actions.contains(id),
        );
        (place, entry)
    });
    let unsaved = connections.unsaved.iter().map(|mounted| {
        let place = Place::Unsaved(mounted.path.clone());
        let (place, entry) = entry(shell, mounted.label.clone(), IconSymbol::Link, place);
        let status = mounted.path.to_string_lossy().into_owned();
        (
            place,
            with_status(entry, &mounted.label, status, true, false),
        )
    });
    let add = icon_button(shell.pictures.symbol(IconSymbol::Plus)).small();
    let add = add.on_press(|shell: &mut MainShell| {
        shell.dispatch(Message::NetworkConnection(
            NetworkConnectionMessage::AddRequested,
        ));
    });
    let add = tooltip(add, tr!("Add Network Connection"));
    let section = SidebarSection::Network;
    let all = iter::once(neighborhood).chain(saved).chain(unsaved);
    let all = arranged(browser, section, all);
    let sidebar = titled(shell, sidebar, section, tr!("Network"), all).section_action(add);
    if connections.entries.is_empty() && connections.unsaved.is_empty() {
        sidebar.section_note(tr!("No saved connections"))
    } else if connections.unavailable.is_some() {
        sidebar.section_note(tr!("Network status unavailable"))
    } else {
        sidebar
    }
}

/// 设备：读不出来、还在读（一个都还没读到）时下面一行灰字。
fn devices(shell: &MainShell, sidebar: Side) -> Side {
    let found = &shell.browser.sidebar_devices;
    let devices = found.devices.iter().map(|device| {
        let icon = match device.locked {
            true => IconSymbol::Lock,
            false => IconSymbol::HardDrive,
        };
        let place = device_place(device);
        let (place, entry) = entry(shell, device.label.clone(), icon, place);
        let entry = with_status(
            entry,
            &device.label,
            device.status_text(),
            device.is_mounted(),
            found.is_action_pending(&device.id),
        );
        (place, entry)
    });
    let section = SidebarSection::Devices;
    let devices = arranged(&shell.browser, section, devices);
    let sidebar = titled(shell, sidebar, section, tr!("Devices"), devices);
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
/// 智能文件夹能拿掉，连着没存的能断开、存下来，LocalSend 的设备能藏起来、从 LocalSend 那里放回来，标签见
/// [`tags::tag_menu`]。别的没有菜单。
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
        Some(Place::Device { id, .. }) => {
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
        Some(Place::LocalSend) => local_send_menu(shell),
        Some(Place::LocalSendDevice(fingerprint)) => vec![item(
            tr!("Hide from Sidebar"),
            IconSymbol::EyeOff,
            Message::Transfer(TransferMessage::SidebarDeviceToggled(fingerprint.clone())),
        )],
        Some(Place::Tag { filter, .. }) => tags::tag_menu(shell, filter, TagSurface::Sidebar),
        Some(Place::Folder(_) | Place::Trash | Place::AllTags | Place::Neighborhood) | None => {
            Vec::new()
        }
    }
}

/// LocalSend 的右键菜单：收藏的设备都在，打着勾的列在它下面；点一下藏起、放回，菜单留着接着点。
fn local_send_menu(shell: &MainShell) -> Vec<MenuItem<MainShell>> {
    let favorites = &shell.browser.user_config().transfer_favorite_devices;
    if favorites.is_empty() {
        return Vec::new();
    }
    let devices = favorites.iter().map(|favorite| {
        let fingerprint = favorite.fingerprint.clone();
        let symbol = device_icon(favorite.device_type.as_deref());
        menu_item(favorite.alias.clone())
            .icon(shell.pictures.symbol(symbol))
            .checked(!favorite.hidden_in_sidebar)
            .on_toggle(move |shell: &mut MainShell| {
                let toggled = TransferMessage::SidebarDeviceToggled(fingerprint.clone());
                shell.dispatch(Message::Transfer(toggled));
            })
    });
    iter::once(menu_item(tr!("Show in Sidebar")))
        .chain(devices)
        .collect()
}

fn device_place(device: &SidebarDeviceEntry) -> Place {
    Place::Device {
        id: device.id.clone(),
        key: device.order_key().to_owned(),
    }
}

/// 现在在哪：侧栏里没有这一处（别的文件夹、不是按一个标签找的搜索）时哪一项都不亮。
fn here(browser: &FileBrowser) -> Option<Place> {
    if let Some(device) = browser
        .sidebar_devices
        .devices
        .iter()
        .find(|device| browser.sidebar_device_is_selected(&device.id))
    {
        return Some(device_place(device));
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
        BrowserLocation::Search(search) => match search.tags_view() {
            Some(TagsView::All) => Some(Place::AllTags),
            Some(TagsView::One) | None => tags::place_of(browser, &search.filters.tags),
        },
        BrowserLocation::Administrator(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use tondo::{Application, Canvas, Damage, FrameContext, InputEvent, PointerButton, Size};
    use tondo_ui::{Runtime, MAIN_WINDOW};

    use super::*;
    use crate::tondo_main::preview_window::tests::shell;

    /// 收起时一台都不列；藏起来的那台只在 LocalSend 的右键菜单里，从那里放回来。
    #[test]
    fn devices_under_local_send_fold_away_and_come_back_after_being_hidden() {
        let mut shell = shell();
        let mut config = crate::config::default_user_config();
        let favorite = |name: &str| crate::config::FavoriteTransferDevice {
            fingerprint: name.to_owned(),
            alias: name.to_owned(),
            custom_alias: false,
            address: None,
            device_type: None,
            added_at: String::new(),
            hidden_in_sidebar: false,
        };
        config.transfer_favorite_devices = vec![favorite("PHONE"), favorite("TABLET")];
        shell.browser = FileBrowser::new(config).0;
        let below = |shell: &MainShell| local_send(shell).len() - 1;
        let fold = || Message::Transfer(TransferMessage::SidebarDevicesFoldToggled);
        let toggle = || Message::Transfer(TransferMessage::SidebarDeviceToggled("PHONE".into()));
        assert_eq!(below(&shell), 2);
        for (message, listed) in [(fold(), 0), (fold(), 2), (toggle(), 1), (toggle(), 2)] {
            shell.dispatch(message);
            assert_eq!(below(&shell), listed);
            // 头一行是「在侧栏显示」。
            assert_eq!(local_send_menu(&shell).len(), 1 + 2);
        }
    }

    /// 在主窗口里把第二个智能文件夹拖到第一个上面：存下的先后跟着换。中间有没画的组（标签），也不会认错是哪一组。
    #[test]
    fn dragging_a_smart_folder_up_changes_the_saved_order() {
        let mut shell = shell();
        let mut config = crate::config::default_user_config();
        config.smart_folders = vec!["甲".to_owned(), "乙".to_owned()];
        shell.browser = FileBrowser::new(config).0;
        let mut runtime = Runtime::new(shell);
        let size = Size {
            width: 1000,
            height: 1400,
        };
        runtime.configure(MAIN_WINDOW, size, 1.0);
        let mut canvas = Canvas::new(size.width, size.height);
        let mut now = std::time::Instant::now();
        let mut frame = |runtime: &mut Runtime<MainShell>| {
            let context = FrameContext {
                now,
                previous_frame: std::time::Duration::ZERO,
            };
            runtime.paint(MAIN_WINDOW, context, &mut canvas, &mut Damage::default());
            now += std::time::Duration::from_millis(16);
        };
        frame(&mut runtime);
        // 收藏空着，不画。
        let places = runtime.app().browser.sidebar_locations.len() as f64 + 2.0;
        let side = runtime.bounds_of::<Nav<MainShell, Option<Place>>>(MAIN_WINDOW)[0];
        use tondo_ui::nav_sizes::{CAPTION_HEIGHT, GROUP_GAP, ROW_GAP, ROW_HEIGHT, TOP};
        let step = f64::from(ROW_HEIGHT + ROW_GAP);
        let first = TOP + GROUP_GAP + CAPTION_HEIGHT + ROW_HEIGHT / 2.0;
        let first = f64::from(side.y) + places * step + f64::from(first);
        let (x, second) = (f64::from(side.x) + 60.0, first + step);
        let mut send = |runtime: &mut Runtime<MainShell>, event| {
            runtime.input(MAIN_WINDOW, event, &mut Default::default());
            frame(runtime);
        };
        let button = PointerButton::Primary;
        send(&mut runtime, InputEvent::PointerMoved { x, y: second });
        send(
            &mut runtime,
            InputEvent::PointerPressed {
                x,
                y: second,
                button,
            },
        );
        for y in [second - 20.0, first - 5.0] {
            send(&mut runtime, InputEvent::PointerMoved { x, y });
        }
        let y = first - 5.0;
        send(&mut runtime, InputEvent::PointerReleased { x, y, button });
        let saved = &runtime.app().browser.user_config().smart_folders;
        assert_eq!(*saved, ["乙", "甲"]);
    }

    /// 收藏的文件夹选了主题里的图标：侧栏画它，这时才去读系统的图标主题。
    #[test]
    fn a_favorite_with_its_own_icon_is_drawn_from_the_icon_theme() {
        let mut shell = shell();
        let games = PathBuf::from("/files/games");
        shell.browser.sidebar_locations = vec![bennu_sidebar::SidebarLocation {
            label: "games".to_owned(),
            path: games.clone(),
            kind: bennu_sidebar::SidebarLocationKind::Bookmark,
        }];
        let mut runtime = Runtime::new(shell);
        let size = Size {
            width: 1000,
            height: 900,
        };
        runtime.configure(MAIN_WINDOW, size, 1.0);
        let mut canvas = Canvas::new(size.width, size.height);
        let mut draw = |runtime: &mut Runtime<MainShell>| {
            let context = FrameContext {
                now: std::time::Instant::now(),
                previous_frame: std::time::Duration::ZERO,
            };
            runtime.paint(MAIN_WINDOW, context, &mut canvas, &mut Damage::default());
            runtime.woken();
        };
        draw(&mut runtime);
        assert!(runtime.app().browser.icon_theme_in_use().is_none());

        let style = file_core::FolderStyle {
            icon: Some(file_core::ChosenIcon::Themed("folder-games".into())),
            ..file_core::FolderStyle::default()
        };
        let handle = runtime.app().handle.clone().expect("窗口开着就有句柄");
        handle.update(move |shell: &mut MainShell| {
            shell.dispatch(Message::FolderStylesRead(vec![(games, style)]));
            let theme = desktop_linux::IconTheme::load(None);
            shell.dispatch(Message::SystemIconThemeChanged(theme.into()));
        });
        runtime.woken();
        draw(&mut runtime);
        assert!(runtime.app().browser.icon_theme_in_use().is_some());
    }
}
