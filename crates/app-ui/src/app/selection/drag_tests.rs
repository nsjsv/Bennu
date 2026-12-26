//! 自己拖着的放下时按修饰键是哪样。放下之后每个去哪见 `landing_tests`，放不放得进、停住打开文件夹见
//! `file_drop/dropped_tests`。

use std::path::{Path, PathBuf};

use bennu_ui_types::keyboard::Modifiers;
use desktop_linux::{FileAccess, StorageDeviceAccess, StorageDeviceId};

use super::own_drag::listed_file;
use crate::app::FileBrowser;
use crate::model::{BrowserLocation, BrowserPaneId, LandingFolder, PendingOperation};
use crate::sidebar_devices::SidebarDeviceEntry;

/// 按着 `modifiers` 把 `source` 放进 `target` 是哪样。
fn dropped(
    browser: &mut FileBrowser,
    modifiers: Modifiers,
    source: &str,
    target: LandingFolder,
) -> &'static str {
    browser.keyboard_modifiers = modifiers;
    browser.drag_from_pane(BrowserPaneId::PRIMARY, listed_file(Path::new(source)));
    let drag = browser.own_drag.take().expect("刚拖起来");
    match browser.dropped_operation(&drag, &target) {
        PendingOperation::Copy(_) => "copy",
        PendingOperation::Move(_) => "move",
        PendingOperation::Link(_) => "link",
    }
}

fn own(folder: &str) -> LandingFolder {
    LandingFolder::own(PathBuf::from(folder))
}

#[test]
fn the_modifiers_held_at_the_drop_choose_what_it_does() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let mut with =
        |modifiers| dropped(&mut browser, modifiers, "/home/me/a.txt", own("/home/me/b"));

    assert_eq!(with(Modifiers::empty()), "move");
    assert_eq!(with(Modifiers::CTRL), "copy");
    assert_eq!(with(Modifiers::ALT), "link");
    assert_eq!(with(Modifiers::CTRL | Modifiers::ALT), "copy");
    // Shift 本身就是移动。
    assert_eq!(with(Modifiers::SHIFT), "move");
    assert_eq!(with(Modifiers::CTRL | Modifiers::SHIFT), "move");
    assert_eq!(with(Modifiers::ALT | Modifiers::SHIFT), "move");
}

/// 有一头在网络上、有一头以管理员身份：链接建不了、靠不住，按移动。
#[test]
fn links_are_only_made_between_folders_on_this_computer() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.sidebar_devices.devices = vec![SidebarDeviceEntry {
        id: StorageDeviceId::new("gvfs"),
        uuid: None,
        label: "gvfs".to_owned(),
        detail: None,
        size_bytes: 0,
        mount_points: vec![PathBuf::from("/run/user/1000/gvfs")],
        access: StorageDeviceAccess::RemoteFilesystem,
        locked: false,
        can_mount: true,
        can_unmount: true,
        removal: None,
    }];
    let mut alt = |source, target| dropped(&mut browser, Modifiers::ALT, source, target);

    let on_phone = "/run/user/1000/gvfs/mtp/DCIM/photo.jpg";
    assert_eq!(alt(on_phone, own("/home/me/photos")), "move");
    assert_eq!(
        alt("/home/me/photo.jpg", own("/run/user/1000/gvfs/mtp/DCIM")),
        "move"
    );
    let locked = LandingFolder {
        directory: PathBuf::from("/srv/locked"),
        access: FileAccess::Administrator,
    };
    assert_eq!(alt("/home/me/photo.jpg", locked), "move");
    assert_eq!(alt("/home/me/photo.jpg", own("/home/me/photos")), "link");

    browser.tab_mut().location = BrowserLocation::Administrator(PathBuf::from("/srv/locked"));
    let from_locked = dropped(
        &mut browser,
        Modifiers::ALT,
        "/srv/locked/a.txt",
        own("/home/me"),
    );
    assert_eq!(from_locked, "move");
}
