//! 左侧栏：常用位置、回收站、从手机接收，收藏，开着的 Bennu 窗口里的文件夹，智能文件夹，标签，网络，设备。先后、样子
//! 和主程序的侧栏一样（在那边拖着换）；选中的那一项就是现在在哪。数据和条目模型来自 `bennu-sidebar`，会话读来放在
//! `session.sidebar()`。

use std::path::PathBuf;

use bennu_localization::tr;
use bennu_preview::entry_icons::EntryIcon;
use bennu_sidebar::entries::selected_sidebar_device;
use bennu_sidebar::{
    SidebarDeviceEntry, SidebarLocation, SidebarLocationKind, SidebarSection, TagTreeRow, TRASH_KEY,
};
use bennu_theme::icons::IconSymbol;
use bennu_tondo::sidebar_tags::tag_entry;
use bennu_ui_types::window;
use desktop_linux::{NetworkConnectionId, StorageDeviceId};
use file_search::TagFilter;
use tondo_ui::{fill, nav, nav_entry, nav_sizes, Element, Nav, NavEntry, Presence};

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
    /// 点开没列在侧栏的标签。
    AllTags,
    /// `key` 是记先后用的（[`SidebarDeviceEntry::order_key`]）。
    Device {
        id: StorageDeviceId,
        key: String,
    },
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

type Side = Nav<PortalShell, Option<Place>>;
type Entry = NavEntry<PortalShell, Option<Place>>;

/// 主程序记先后时认得出这一项的键；不在主程序侧栏里的排在它那一组最后。
fn key(place: &Place) -> String {
    match place {
        Place::Folder(path) => path.to_string_lossy().into_owned(),
        Place::Trash => TRASH_KEY.to_owned(),
        Place::PhoneReceive => "phone-receive".to_owned(),
        Place::AllTags => "all-tags".to_owned(),
        Place::SmartFolder(query) => query.clone(),
        Place::Tag { key, .. } | Place::Device { key, .. } => key.clone(),
        Place::Connection(id) => id.as_str().to_owned(),
    }
}

/// 一次画侧栏要的。
struct Rail<'a> {
    shell: &'a PortalShell,
    portal: window::Id,
    session: &'a PickerSession,
}

impl Rail<'_> {
    fn entry(&self, label: String, symbol: IconSymbol, place: Place) -> (Place, Entry) {
        let icon = self.shell.pictures.symbol(symbol);
        (place.clone(), nav_entry(label, icon, Some(place)))
    }

    /// 会挂上的一项（设备、网络连接）：没挂上的画淡，停在上面说名字和现在怎么样。
    fn mounted_entry(
        &self,
        (label, symbol, place): (String, IconSymbol, Place),
        mounted: bool,
        status: String,
    ) -> (Place, Entry) {
        let presence = match mounted {
            true => Presence::Here,
            false => Presence::Away,
        };
        let hint = format!("{label} · {status}");
        let (place, entry) = self.entry(label, symbol, place);
        (place, entry.presence(presence).hint(hint))
    }

    fn arranged(
        &self,
        section: SidebarSection,
        entries: impl IntoIterator<Item = (Place, Entry)>,
    ) -> Vec<Entry> {
        let keyed = entries
            .into_iter()
            .map(|(place, entry)| (key(&place), entry))
            .collect();
        let order = &self.session.sidebar().order;
        order
            .entries(section, keyed, |(key, _)| key)
            .into_iter()
            .map(|(_, entry)| entry)
            .collect()
    }

    fn folders(&self, favorite: bool) -> impl Iterator<Item = (Place, Entry)> + '_ {
        let locations = self.session.sidebar().locations.iter();
        locations
            .filter(move |location| location.kind.is_user_favorite() == favorite)
            .map(move |location| {
                let symbol = location_symbol(location);
                let place = Place::Folder(location.path.clone());
                let (place, entry) = self.entry(location.display_label(), symbol, place);
                // 只读了收藏的，主目录这些有自己的图标。
                let entry = match self.session.sidebar().folder_styles.get(&location.path) {
                    Some(style) => entry.picture(self.shell.pictures.styled_entry_icon(
                        EntryIcon::Monochrome(symbol),
                        Some(style),
                        self.shell.dark(),
                        nav_sizes::ICON,
                    )),
                    None => entry,
                };
                (place, entry)
            })
    }

    /// 接着画 `section` 这一组；空的不画。
    fn section(&self, side: Side, section: SidebarSection) -> Side {
        let sidebar = self.session.sidebar();
        let (caption, entries) = match section {
            SidebarSection::Places => {
                let trash = self.entry(tr!("Trash"), IconSymbol::Trash, Place::Trash);
                let phone = self.session.offers_phone_receive().then(|| {
                    self.entry(
                        tr!("Receive from Phone"),
                        IconSymbol::Smartphone,
                        Place::PhoneReceive,
                    )
                });
                let all = self.folders(false).chain([trash]).chain(phone);
                return side.section("", self.arranged(section, all));
            }
            SidebarSection::Favorites => {
                let favorites: Vec<Entry> = self.folders(true).map(|(_, entry)| entry).collect();
                let side = self.titled(side, section, tr!("Favorites"), favorites);
                return self.bennu_folders(side);
            }
            SidebarSection::SmartFolders => {
                let queries = sidebar.smart_folders.iter().map(|query| {
                    let place = Place::SmartFolder(query.clone());
                    self.entry(query.clone(), IconSymbol::Search, place).1
                });
                (tr!("Smart Folders"), queries.collect())
            }
            SidebarSection::Tags => {
                let tree = &sidebar.tag_tree;
                let mut entries: Vec<Entry> = tree.listed().map(|row| self.tag(row)).collect();
                if tree.tucked().next().is_some() {
                    let portal = self.portal;
                    let label = tr!("All tags");
                    let (_, all) = self.entry(label, IconSymbol::Tag, Place::AllTags);
                    let toggle = move |shell: &mut PortalShell| {
                        shell.session_message(portal, SessionMessage::SidebarAllTagsToggled);
                    };
                    entries.push(all.folds(tree.all_shown(), toggle));
                }
                if tree.all_shown() {
                    entries.extend(tree.tucked().map(|row| self.tag(row)));
                }
                (tr!("Tags"), entries)
            }
            SidebarSection::Network => {
                let saved = sidebar.connections.iter().map(|connection| {
                    let place = Place::Connection(connection.id().clone());
                    self.mounted_entry(
                        (connection.label(), IconSymbol::Link, place),
                        connection.mount_path().is_some(),
                        connection.status_text(),
                    )
                });
                let unsaved = sidebar.unsaved_connections.iter().map(|mounted| {
                    let place = Place::Folder(mounted.path.clone());
                    let status = mounted.path.to_string_lossy().into_owned();
                    self.mounted_entry(
                        (mounted.label.clone(), IconSymbol::Link, place),
                        true,
                        status,
                    )
                });
                (tr!("Network"), self.arranged(section, saved.chain(unsaved)))
            }
            SidebarSection::Devices => {
                let devices = sidebar.devices.iter().map(|device| {
                    let icon = match device.locked {
                        true => IconSymbol::Lock,
                        false => IconSymbol::HardDrive,
                    };
                    let place = device_place(device);
                    self.mounted_entry(
                        (device.label.clone(), icon, place),
                        device.is_mounted(),
                        device.status_text(),
                    )
                });
                (tr!("Devices"), self.arranged(section, devices))
            }
        };
        self.titled(side, section, caption, entries)
    }

    /// 空的不画；点小标题收起、展开。
    fn titled(
        &self,
        side: Side,
        section: SidebarSection,
        caption: String,
        entries: Vec<Entry>,
    ) -> Side {
        if entries.is_empty() {
            return side;
        }
        let portal = self.portal;
        let folded = self.session.sidebar().folded.contains(section);
        side.section(caption, entries)
            .section_folds(!folded, move |shell: &mut PortalShell| {
                let toggled = SessionMessage::SidebarSectionFoldToggled { section };
                shell.session_message(portal, toggled);
            })
    }

    fn tag(&self, row: &TagTreeRow) -> Entry {
        let filter = tag_row_filter(row);
        let files = self.session.sidebar().known_tags.files(&filter);
        let place = Place::Tag {
            filter,
            key: row.key.clone(),
        };
        let portal = self.portal;
        tag_entry(
            row,
            files,
            Some(place),
            move |shell: &mut PortalShell, key| {
                shell.session_message(portal, SessionMessage::SidebarTagFoldToggled { key });
            },
        )
    }

    /// 开着的 Bennu 窗口里的文件夹，跟在收藏后面；一个窗口都没开时不画。
    fn bennu_folders(&self, side: Side) -> Side {
        let folders = &self.session.sidebar().bennu_folders;
        if folders.is_empty() {
            return side;
        }
        let entries = folders.iter().map(|folder| {
            let name = folder.file_name().map_or_else(
                || folder.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            let place = Place::Folder(folder.clone());
            self.entry(name, IconSymbol::FolderOpen, place).1
        });
        let portal = self.portal;
        let folded = self.session.sidebar().bennu_folders_folded;
        side.section(tr!("Open in Bennu"), entries).section_folds(
            !folded,
            move |shell: &mut PortalShell| {
                shell.session_message(portal, SessionMessage::SidebarBennuFoldersFoldToggled);
            },
        )
    }
}

pub(super) fn sidebar(
    shell: &PortalShell,
    portal: window::Id,
    session: &PickerSession,
) -> Element<PortalShell> {
    let rail = Rail {
        shell,
        portal,
        session,
    };
    let sections = session.sidebar().order.sections();
    let side = sections
        .into_iter()
        .fold(nav(here(session)), |side, section| {
            rail.section(side, section)
        });
    side.on_select(move |shell: &mut PortalShell, place| {
        let message = match place.expect("侧栏里的每一项都是一个地方") {
            Place::Folder(path) => SessionMessage::SidebarLocationPressed { path },
            Place::Trash => SessionMessage::SidebarTrashPressed,
            Place::PhoneReceive => SessionMessage::PhoneReceive(PhoneReceiveMessage::Requested),
            Place::SmartFolder(query) => SessionMessage::SidebarSmartFolderPressed { query },
            Place::Tag { filter, .. } => SessionMessage::SidebarTagPressed { filter },
            Place::AllTags => SessionMessage::SidebarAllTagsToggled,
            Place::Device { id, .. } => SessionMessage::SidebarDevicePressed { id },
            Place::Connection(id) => SessionMessage::SidebarConnectionPressed { id },
        };
        shell.session_message(portal, message);
    })
    .width(fill())
    .into()
}

fn device_place(device: &SidebarDeviceEntry) -> Place {
    Place::Device {
        id: device.id.clone(),
        key: device.order_key().to_owned(),
    }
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
            return Some(Place::Tag {
                filter: filter.clone(),
                key: file_core::tag_key(&filter.name),
            });
        }
        PickerLocation::Directory(_) | PickerLocation::Search(_) => {}
    }
    let directory = session.target_directory()?;
    if let Some(device) = selected_sidebar_device(&sidebar.devices, directory) {
        return Some(device_place(device));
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
