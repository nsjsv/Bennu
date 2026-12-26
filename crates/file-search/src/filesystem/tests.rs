use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use crate::config::{SearchExcludeRules, SearchIndexConfig};
use crate::error::SearchError;
use crate::model::SearchFileKind;

use super::{
    can_descend, classify_path_error, FilesystemObservation, LocalFilesystemBoundary,
    TraversalDepth,
};

#[test]
fn permission_denied_is_classified_as_inaccessible() {
    let scope = Path::new("/tmp/private");
    let observation = classify_path_error::<()>(
        scope,
        std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    );

    assert!(matches!(
        observation,
        FilesystemObservation::Inaccessible { scope: observed_scope }
            if observed_scope == scope
    ));
}

/// 按名字找：名字通不过的文件不交出来（也不看磁盘），目录都交出来、往下走，下面名字对上的照样交。
#[test]
fn walking_by_name_skips_other_files_but_still_enters_every_folder() {
    let content = tempdir().unwrap();
    fs::create_dir(content.path().join("folder")).unwrap();
    fs::write(content.path().join("folder/needle.txt"), "x").unwrap();
    fs::write(content.path().join("folder/other.txt"), "x").unwrap();
    fs::write(content.path().join("top.txt"), "x").unwrap();

    let boundary =
        LocalFilesystemBoundary::open(content.path(), &SearchExcludeRules::new(Vec::new()))
            .unwrap();
    let FilesystemObservation::Complete(mut walker) = boundary
        .walk_root(TraversalDepth::Recursive, &CancellationToken::new())
        .unwrap()
    else {
        panic!("temporary directory root must be observable");
    };
    let mut entries = Vec::new();
    while let Some(event) = walker
        .next_event_keeping(|name| name.to_string_lossy().contains("needle"))
        .unwrap()
    {
        if let super::TraversalEvent::Entry(entry) = event {
            assert!(entry.metadata().len() > 0 || entry.kind() == SearchFileKind::Directory);
            entries.push(entry.path().to_path_buf());
        }
    }
    entries.sort();

    assert_eq!(
        entries,
        [
            content.path().join("folder"),
            content.path().join("folder/needle.txt")
        ]
    );
}

#[test]
fn symlink_is_an_entry_but_its_target_is_not_walked() {
    let content = tempdir().unwrap();
    let external = tempdir().unwrap();
    fs::write(external.path().join("outside.txt"), "outside").unwrap();
    symlink(external.path(), content.path().join("linked-directory")).unwrap();

    let boundary =
        LocalFilesystemBoundary::open(content.path(), &SearchExcludeRules::new(Vec::new()))
            .unwrap();
    let FilesystemObservation::Complete(mut walker) = boundary
        .walk_root(TraversalDepth::Recursive, &CancellationToken::new())
        .unwrap()
    else {
        panic!("temporary directory root must be observable");
    };
    let mut entries = Vec::new();
    while let Some(event) = walker.next_event().unwrap() {
        if let super::TraversalEvent::Entry(entry) = event {
            entries.push((entry.path().to_path_buf(), entry.kind()));
        }
    }

    assert!(entries.contains(&(
        content.path().join("linked-directory"),
        SearchFileKind::Symlink
    )));
    assert!(!entries
        .iter()
        .any(|(path, _)| path.ends_with("outside.txt")));
}

/// 一条超过 PATH_MAX 的路径只让它自己看不到，整次扫描照样走完，别的文件照样收进来。
#[test]
fn a_path_too_long_to_read_is_inaccessible_and_the_walk_goes_on() {
    let content = tempdir().unwrap();
    fs::write(content.path().join("top.txt"), "top").unwrap();
    // 先建短名字的 25 层，再从最深一层往上逐层改成 200 字节的名字：每次改名用到的路径都还短，
    // 改完整条路径超过 4096 字节。
    let depth = 25;
    let short =
        |level: usize| (0..=level).fold(content.path().join("deep"), |path, _| path.join("d"));
    fs::create_dir_all(short(depth - 1)).unwrap();
    for level in (0..depth).rev() {
        let from = short(level);
        fs::rename(&from, from.with_file_name("x".repeat(200))).unwrap();
    }

    let boundary =
        LocalFilesystemBoundary::open(content.path(), &SearchExcludeRules::new(Vec::new()))
            .unwrap();
    let FilesystemObservation::Complete(mut walker) = boundary
        .walk_root(TraversalDepth::Recursive, &CancellationToken::new())
        .unwrap()
    else {
        panic!("temporary directory root must be observable");
    };
    let (mut entries, mut inaccessible) = (Vec::new(), 0);
    while let Some(event) = walker.next_event().unwrap() {
        match event {
            super::TraversalEvent::Entry(entry) => entries.push(entry.path().to_path_buf()),
            super::TraversalEvent::Observation(FilesystemObservation::Inaccessible { .. }) => {
                inaccessible += 1
            }
            super::TraversalEvent::Observation(_) => {}
        }
    }

    assert!(entries.contains(&content.path().join("top.txt")));
    assert_eq!(inaccessible, 1);
}

#[test]
fn recursive_descent_requires_a_real_directory_on_the_root_device() {
    assert!(can_descend(
        SearchFileKind::Directory,
        7,
        7,
        TraversalDepth::Recursive
    ));
    assert!(!can_descend(
        SearchFileKind::Directory,
        8,
        7,
        TraversalDepth::Recursive
    ));
    assert!(!can_descend(
        SearchFileKind::Symlink,
        7,
        7,
        TraversalDepth::Recursive
    ));
    assert!(!can_descend(
        SearchFileKind::Directory,
        7,
        7,
        TraversalDepth::DirectChildren
    ));
}

#[test]
fn hidden_nomedia_and_configured_subtrees_share_one_boundary() {
    let content = tempdir().unwrap();
    let hidden = content.path().join(".hidden");
    let media = content.path().join("media");
    let excluded = content.path().join("excluded");
    fs::create_dir(&hidden).unwrap();
    fs::create_dir(&media).unwrap();
    fs::create_dir(&excluded).unwrap();
    fs::write(hidden.join("hidden.txt"), "hidden").unwrap();
    fs::write(media.join(".nomedia"), "").unwrap();
    fs::write(media.join("media.txt"), "media").unwrap();
    fs::write(excluded.join("excluded.txt"), "excluded").unwrap();
    fs::write(content.path().join("visible.txt"), "visible").unwrap();

    let rules = SearchExcludeRules::new(vec![excluded]);
    let boundary = LocalFilesystemBoundary::open(content.path(), &rules).unwrap();
    let FilesystemObservation::Complete(mut walker) = boundary
        .walk_root(TraversalDepth::Recursive, &CancellationToken::new())
        .unwrap()
    else {
        panic!("temporary directory root must be observable");
    };
    let mut names = Vec::new();
    while let Some(event) = walker.next_event().unwrap() {
        if let super::TraversalEvent::Entry(entry) = event {
            names.push(super::display_name(entry.path()));
        }
    }

    assert_eq!(names, vec!["visible.txt"]);
}

#[test]
fn local_entry_cannot_bypass_an_ignored_ancestor() {
    let content = tempdir().unwrap();
    let hidden = content.path().join(".hidden");
    fs::create_dir(&hidden).unwrap();
    let path = hidden.join("secret.txt");
    fs::write(&path, "secret").unwrap();

    let boundary =
        LocalFilesystemBoundary::open(content.path(), &SearchExcludeRules::new(Vec::new()))
            .unwrap();

    assert!(matches!(
        boundary.inspect_path(&path).unwrap(),
        FilesystemObservation::PolicyExcluded { .. }
    ));
}

#[test]
fn nested_root_is_delegated_without_deleting_or_duplicate_traversal() {
    let content = tempdir().unwrap();
    let nested_root = content.path().join("nested-root");
    let nested_file = nested_root.join("owned-by-nested-root.txt");
    fs::create_dir(&nested_root).unwrap();
    fs::write(&nested_file, "nested").unwrap();

    let config = SearchIndexConfig {
        roots: vec![content.path().to_path_buf(), nested_root.clone()],
        ..SearchIndexConfig::default()
    };
    let rules = SearchExcludeRules::from_index_config(&config).unwrap();
    let home_boundary = LocalFilesystemBoundary::open(content.path(), &rules).unwrap();
    let FilesystemObservation::Complete(mut home_walker) = home_boundary
        .walk_root(TraversalDepth::Recursive, &CancellationToken::new())
        .unwrap()
    else {
        panic!("temporary directory root must be observable");
    };
    let mut delegated = false;
    let mut home_saw_nested_file = false;
    while let Some(event) = home_walker.next_event().unwrap() {
        match event {
            super::TraversalEvent::Observation(FilesystemObservation::DelegatedToNestedRoot {
                scope,
            }) if scope == nested_root => delegated = true,
            super::TraversalEvent::Entry(entry) if entry.path() == nested_file => {
                home_saw_nested_file = true
            }
            _ => {}
        }
    }

    let nested_boundary = LocalFilesystemBoundary::open(&nested_root, &rules).unwrap();
    let FilesystemObservation::Complete(mut nested_walker) = nested_boundary
        .walk_root(TraversalDepth::Recursive, &CancellationToken::new())
        .unwrap()
    else {
        panic!("nested temporary directory root must be observable");
    };
    let mut nested_saw_file = false;
    while let Some(event) = nested_walker.next_event().unwrap() {
        if let super::TraversalEvent::Entry(entry) = event {
            nested_saw_file |= entry.path() == nested_file;
        }
    }

    assert!(delegated);
    assert!(!home_saw_nested_file);
    assert!(nested_saw_file);
}

#[test]
fn missing_root_reports_the_root_path() {
    let content = tempdir().unwrap();
    let missing = content.path().join("missing");

    let error =
        LocalFilesystemBoundary::open(&missing, &SearchExcludeRules::new(Vec::new())).unwrap_err();

    assert!(matches!(error, SearchError::Io { path, .. } if path == missing));
}

#[test]
fn symlink_root_is_rejected_without_following_its_target() {
    let target = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let linked_root = parent.path().join("linked-root");
    symlink(target.path(), &linked_root).unwrap();

    let error = LocalFilesystemBoundary::open(&linked_root, &SearchExcludeRules::new(Vec::new()))
        .unwrap_err();

    assert!(matches!(error, SearchError::Io { path, .. } if path == linked_root));
}
