//! 链接指向什么：补信息、显示时补、监视器、回收站几条路记下的一样；条目自己的种类始终是链接，
//! 排序不跟着变。

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use tokio_util::sync::CancellationToken;

use crate::directory_metadata::{
    complete_entry_from_metadata, AccountNames, DiscoveredDirectoryEntry,
};
use crate::{
    discover_directory_with_progress, read_entry_attributes, resolve_directory_metadata,
    sort_entries, DirectoryEntry, DirectoryMetadataRequest, DirectoryMetadataRequirement, FileKind,
    LinkTarget, ScanOptions, TagColor,
};

const LINKS: [(&str, Option<LinkTarget>, FileKind); 4] = [
    (
        "to-folder",
        Some(LinkTarget::Directory),
        FileKind::Directory,
    ),
    ("to-photo.png", Some(LinkTarget::File), FileKind::File),
    ("to-pipe", Some(LinkTarget::Other), FileKind::Other),
    ("broken", Some(LinkTarget::Missing), FileKind::Symlink),
];

/// 一个文件夹、一张图、一个管道，各有一个链接指着；再一个指向不在的东西的坏链接。
fn links_to_everything() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("folder")).unwrap();
    fs::write(root.join("photo.png"), b"png").unwrap();
    rustix::fs::mknodat(
        rustix::fs::CWD,
        root.join("pipe"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    for (link, target) in [
        ("to-folder", "folder"),
        ("to-photo.png", "photo.png"),
        ("to-pipe", "pipe"),
        ("broken", "missing"),
    ] {
        std::os::unix::fs::symlink(root.join(target), root.join(link)).unwrap();
    }
    directory
}

async fn discovered_links(root: &Path) -> Vec<DirectoryEntry> {
    let discovery = discover_directory_with_progress(
        root,
        ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    LINKS
        .iter()
        .map(|(name, _, _)| {
            discovery
                .entries
                .iter()
                .find(|entry| entry.name() == *name)
                .unwrap()
                .display_entry()
        })
        .collect()
}

fn assert_links_followed(entries: &[DirectoryEntry]) {
    for (entry, (name, target, followed)) in entries.iter().zip(LINKS) {
        assert_eq!(entry.name(), name);
        assert_eq!(entry.kind(), FileKind::Symlink, "{name}");
        assert_eq!(entry.link_target(), target, "{name}");
        assert_eq!(entry.metadata().link_target, target, "{name}");
        assert_eq!(entry.followed_kind(), followed, "{name}");
        assert_eq!(entry.is_broken_symlink(), name == "broken", "{name}");
    }
}

#[tokio::test]
async fn every_path_records_what_a_link_points_to() {
    let directory = links_to_everything();
    let root = directory.path();

    // 列出来时还不知道：不碰链接目标。
    let resolved = discovered_links(root).await;
    for entry in &resolved {
        assert_eq!(entry.link_target(), None);
        assert_eq!(entry.followed_kind(), FileKind::Symlink);
    }
    resolve_directory_metadata(
        crate::DirectoryMetadataResolver::new(root.to_path_buf()),
        DirectoryMetadataRequest {
            request_generation: 1,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: resolved.clone(),
        },
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_links_followed(&resolved);

    let shown = discovered_links(root).await;
    assert!(
        read_entry_attributes(&shown),
        "filling in a link is worth a redraw"
    );
    assert_links_followed(&shown);

    let path_of = |(name, _, _): &(&str, _, _)| root.join(name);
    let watched = LINKS
        .iter()
        .map(|link| {
            let path = path_of(link);
            DiscoveredDirectoryEntry::with_complete_filesystem_metadata(
                path.clone(),
                OsString::from(link.0),
                FileKind::Symlink,
                false,
                &fs::symlink_metadata(&path).unwrap(),
            )
            .display_entry()
        })
        .collect::<Vec<_>>();
    assert_links_followed(&watched);

    let trashed = LINKS
        .iter()
        .map(|link| {
            let path = path_of(link);
            let metadata = fs::symlink_metadata(&path).unwrap();
            let names = &mut AccountNames::default();
            complete_entry_from_metadata(path, OsString::from(link.0), false, &metadata, names)
        })
        .collect::<Vec<_>>();
    assert_links_followed(&trashed);
}

/// 显示时补过一次，再显示不再读，也不再报要重画。
#[tokio::test]
async fn showing_a_link_again_reads_nothing() {
    let directory = links_to_everything();
    let shown = discovered_links(directory.path()).await;

    assert!(read_entry_attributes(&shown));
    assert!(!read_entry_attributes(&shown));
}

/// 排序看链接本身：指向文件夹的链接知道指向什么之前、之后都排在文件里。
#[tokio::test]
async fn a_link_to_a_folder_sorts_among_files_before_and_after_it_is_followed() {
    let directory = links_to_everything();
    let root = directory.path();
    let discovery = discover_directory_with_progress(
        root,
        ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    let mut entries = discovery
        .entries
        .iter()
        .map(DiscoveredDirectoryEntry::display_entry)
        .collect::<Vec<_>>();
    let names = |entries: &[DirectoryEntry]| {
        entries
            .iter()
            .map(|entry| entry.name().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    let options = ScanOptions::default();
    assert!(options.directories_first);

    sort_entries(&mut entries, &options);
    let before = names(&entries);
    read_entry_attributes(&entries);
    sort_entries(&mut entries, &options);

    assert_eq!(names(&entries), before);
    assert_eq!(before[0], "folder");
    assert_ne!(before[1], "to-folder");
}

/// 指向带样式的文件夹的链接：显示时那一趟读出目标的样式（扩展属性跟着链接读）。
#[tokio::test]
async fn a_shown_link_to_a_styled_folder_carries_its_style() {
    let directory = links_to_everything();
    xattr::set(
        directory.path().join("folder"),
        crate::folder_style::FOLDER_STYLE_ATTRIBUTE,
        b"color\0blue\0",
    )
    .unwrap();
    let shown = discovered_links(directory.path()).await;

    read_entry_attributes(&shown);

    assert_eq!(shown[0].folder_style().unwrap().color, Some(TagColor::Blue));
    assert!(shown[1].folder_style().unwrap().is_default());
}

/// 没读过的链接换上已知标签时不把样式当成没有：可能指向文件夹，显示时连样式一起读。
#[tokio::test]
async fn known_tags_leave_an_unread_link_to_be_read() {
    let directory = links_to_everything();
    let shown = discovered_links(directory.path()).await;

    assert_eq!(shown[0].with_tags(Vec::new()).folder_style(), None);
}
