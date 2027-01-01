use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use std::os::unix::ffi::{OsStrExt, OsStringExt};

use tokio_util::sync::CancellationToken;

use crate::directory_metadata::{complete_entry_from_metadata, AccountNames};
use crate::scan::is_hidden_name;
use crate::{compare_entries, FileError, ScanOptions, ScanWarning};

use super::catalog::{discover_trash_locations, trash_object_identity, TrashLocationCatalog};
use super::model::{TrashEntry, TrashEntryIdentity, TrashLocationGuard, TrashScan};
use super::trash_info::read_trash_info;

pub async fn scan_trash(options: ScanOptions) -> Result<TrashScan, FileError> {
    scan_trash_with_cancellation(options, CancellationToken::new()).await
}

pub async fn scan_trash_with_cancellation(
    options: ScanOptions,
    cancellation: CancellationToken,
) -> Result<TrashScan, FileError> {
    if cancellation.is_cancelled() {
        return Err(FileError::Cancelled);
    }
    let worker_cancellation = cancellation.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let catalog = discover_trash_locations(&worker_cancellation)?;
        scan_trash_with_catalog(options, worker_cancellation, catalog)
    })
    .await
    .map_err(|join_error| FileError::Trash {
        path: PathBuf::from("/proc/self/mountinfo"),
        message: format!("Trash scan worker failed: {join_error}"),
    })?;
    if cancellation.is_cancelled() {
        return Err(FileError::Cancelled);
    }
    outcome
}

/// 回收站里有没有东西可清：看到头一个就答，几万个也一样快。有读不了的地方也算有，清空时会说是哪里、为什么。
pub async fn trash_has_entries() -> Result<bool, FileError> {
    tokio::task::spawn_blocking(|| {
        discover_trash_locations(&CancellationToken::new()).map(|catalog| has_entries(&catalog))
    })
    .await
    .expect("只读文件夹，不会崩，也没人取消它")
}

fn has_entries(catalog: &TrashLocationCatalog) -> bool {
    let holds_an_item = |location: &TrashLocationGuard| {
        fs::read_dir(&location.info.path).map_or(true, |mut entries| {
            entries.any(|entry| {
                entry.map_or(true, |entry| trash_item_name(&entry.file_name()).is_some())
            })
        })
    };
    !catalog.warnings.is_empty() || catalog.locations.iter().any(holds_an_item)
}

pub(super) fn scan_trash_with_catalog(
    options: ScanOptions,
    cancellation: CancellationToken,
    catalog: TrashLocationCatalog,
) -> Result<TrashScan, FileError> {
    check_cancellation(&cancellation)?;
    let mut entries = Vec::new();
    let mut skipped = catalog.warnings;
    let mut account_names = AccountNames::default();

    for location in catalog.locations {
        check_cancellation(&cancellation)?;
        let info_entries = match fs::read_dir(&location.info.path) {
            Ok(entries) => entries,
            Err(error) => {
                skipped.push(warning(&location.info.path, error));
                continue;
            }
        };
        for info_entry in info_entries {
            check_cancellation(&cancellation)?;
            let info_entry = match info_entry {
                Ok(info_entry) => info_entry,
                Err(error) => {
                    skipped.push(warning(&location.info.path, error));
                    continue;
                }
            };
            let info_name = info_entry.file_name();
            let Some(item_name) = trash_item_name(&info_name) else {
                continue;
            };
            let info_path = info_entry.path();
            let parsed = match read_trash_info(
                &info_path,
                location.original_path_base,
                &location.top_directory,
            ) {
                Ok(parsed) => parsed,
                Err(problem) => {
                    skipped.push(problem);
                    continue;
                }
            };
            skipped.extend(parsed.warnings);

            let display_name = parsed
                .original_path
                .file_name()
                .map(OsStr::to_os_string)
                .unwrap_or_else(|| item_name.clone());
            let is_hidden = is_hidden_name(&display_name);
            // 回收站视图按原名显示，隐藏与否也看原名。
            if !options.includes_entry(&location.files.path, &display_name) {
                continue;
            }
            let trash_path = location.files.path.join(&item_name);
            let payload_metadata = match fs::symlink_metadata(&trash_path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    skipped.push(warning(&trash_path, error));
                    continue;
                }
            };
            let payload_identity = trash_object_identity(&payload_metadata);
            let entry = complete_entry_from_metadata(
                trash_path.clone(),
                display_name,
                is_hidden,
                &payload_metadata,
                &mut account_names,
            );
            entries.push(TrashEntry {
                trash_path,
                info_path,
                original_path: parsed.original_path,
                deletion_date: parsed.deletion_date,
                entry,
                identity: Some(TrashEntryIdentity {
                    location: location.clone(),
                    item_name,
                    info: parsed.identity,
                    payload: payload_identity,
                }),
            });
        }
    }

    entries.sort_unstable_by(|left, right| {
        compare_entries(&left.entry, &right.entry, &options)
            .then_with(|| left.trash_path.cmp(&right.trash_path))
    });
    Ok(TrashScan { entries, skipped })
}

fn check_cancellation(cancellation: &CancellationToken) -> Result<(), FileError> {
    if cancellation.is_cancelled() {
        Err(FileError::Cancelled)
    } else {
        Ok(())
    }
}

/// `files/` 里这一项的名字。`.`、`..` 不是一项：拼到 `files/` 后面指的是 `files/` 自己或整个回收站，
/// 当成条目删掉就清空了回收站。
fn trash_item_name(info_name: &OsStr) -> Option<OsString> {
    let bytes = info_name.as_bytes();
    let stem = bytes.strip_suffix(b".trashinfo")?;
    (!matches!(stem, b"" | b"." | b"..")).then(|| OsString::from_vec(stem.to_vec()))
}

fn warning(path: &Path, error: io::Error) -> ScanWarning {
    ScanWarning {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use tempfile::tempdir;

    use super::super::catalog::{discover_trash_locations_from_mountinfo, effective_user_id};
    use super::*;

    fn create_location(root: &Path) {
        fs::create_dir_all(root.join("files")).unwrap();
        fs::create_dir_all(root.join("info")).unwrap();
        for path in [root.to_path_buf(), root.join("files"), root.join("info")] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }

    #[test]
    fn scan_combines_home_and_volume_entries_and_keeps_entry_failures_local() {
        let fixture = tempdir().unwrap();
        let data_home = fixture.path().join("data");
        let home_root = data_home.join("Trash");
        create_location(&home_root);
        let home_original = fixture.path().join("home-original.txt");
        fs::write(home_root.join("files/home-entry"), b"home").unwrap();
        fs::write(
            home_root.join("info/home-entry.trashinfo"),
            format!(
                "[Trash Info]\nPath={}\nDeletionDate=2026-08-02T12:00:00\n",
                home_original.display()
            ),
        )
        .unwrap();
        fs::write(
            home_root.join("info/bad.trashinfo"),
            b"[Trash Info]\nPath=%ZZ\n",
        )
        .unwrap();
        let visible_original = fixture.path().join("visible-original.txt");
        fs::write(home_root.join("files/.opaque-storage-name"), b"visible").unwrap();
        fs::write(
            home_root.join("info/.opaque-storage-name.trashinfo"),
            format!(
                "[Trash Info]\nPath={}\nDeletionDate=2026-08-02T12:30:00\n",
                visible_original.display()
            ),
        )
        .unwrap();

        let volume = fixture.path().join("volume");
        fs::create_dir(&volume).unwrap();
        let private_root = volume.join(format!(".Trash-{}", effective_user_id()));
        create_location(&private_root);
        fs::write(private_root.join("files/volume-entry"), b"volume").unwrap();
        fs::write(
            private_root.join("info/volume-entry.trashinfo"),
            b"[Trash Info]\nPath=folder/item.txt\nDeletionDate=2026-08-02T13:00:00\n",
        )
        .unwrap();
        let mountinfo = format!("1 0 8:1 / {} rw - ext4 /dev/test rw\n", volume.display());
        let catalog = discover_trash_locations_from_mountinfo(
            &data_home,
            effective_user_id(),
            mountinfo.as_bytes(),
        )
        .unwrap();

        let scan =
            scan_trash_with_catalog(ScanOptions::default(), CancellationToken::new(), catalog)
                .unwrap();

        assert_eq!(scan.entries.len(), 3);
        assert!(scan.entries.iter().any(|entry| {
            entry.original_path == home_original
                && entry.entry.name().to_string_lossy() == "home-original.txt"
                && entry.entry.path() == entry.trash_path
        }));
        assert!(scan.entries.iter().any(|entry| {
            entry.original_path == volume.join("folder/item.txt")
                && entry.entry.name().to_string_lossy() == "item.txt"
        }));
        assert!(scan.entries.iter().any(|entry| {
            entry.original_path == visible_original
                && entry.entry.name().to_string_lossy() == "visible-original.txt"
                && !entry.entry.is_hidden()
        }));
        assert_eq!(scan.skipped.len(), 1);
    }

    #[test]
    fn info_files_naming_the_files_directory_or_the_trash_root_are_not_entries() {
        let fixture = tempdir().unwrap();
        let data_home = fixture.path().join("data");
        let home_root = data_home.join("Trash");
        create_location(&home_root);
        fs::write(home_root.join("files/kept"), b"kept").unwrap();
        for info_name in ["kept", ".", ".."] {
            fs::write(
                home_root.join(format!("info/{info_name}.trashinfo")),
                format!(
                    "[Trash Info]\nPath={}\nDeletionDate=2026-08-02T12:00:00\n",
                    fixture.path().join("original").display()
                ),
            )
            .unwrap();
        }
        let catalog =
            discover_trash_locations_from_mountinfo(&data_home, effective_user_id(), b"").unwrap();

        let scan =
            scan_trash_with_catalog(ScanOptions::default(), CancellationToken::new(), catalog)
                .unwrap();

        let item_names = scan
            .entries
            .iter()
            .map(|entry| entry.trash_path.clone())
            .collect::<Vec<_>>();
        assert_eq!(item_names, [home_root.join("files/kept")]);
    }

    #[test]
    fn only_something_to_empty_or_a_place_that_cannot_be_read_counts_as_not_empty() {
        let fixture = tempdir().unwrap();
        let data_home = fixture.path().join("data");
        let info = data_home.join("Trash/info");
        let not_empty = || {
            has_entries(
                &discover_trash_locations_from_mountinfo(&data_home, effective_user_id(), b"")
                    .unwrap(),
            )
        };
        assert!(!not_empty(), "从没删过东西");
        create_location(&data_home.join("Trash"));
        assert!(!not_empty());
        // 名字是 `.`、`..` 的不是条目，清空时不碰。
        fs::write(info.join("..trashinfo"), b"").unwrap();
        assert!(!not_empty());
        fs::write(info.join("kept.trashinfo"), b"").unwrap();
        assert!(not_empty());

        fs::remove_dir_all(&info).unwrap();
        fs::write(&info, b"").unwrap();
        assert!(not_empty(), "读不了的要问，清空时才说得出为什么");
    }

    #[test]
    fn canceled_scan_stops_before_reading_locations() {
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let error = scan_trash_with_catalog(
            ScanOptions::default(),
            cancellation,
            TrashLocationCatalog {
                locations: Vec::new(),
                warnings: Vec::new(),
            },
        )
        .unwrap_err();
        assert!(matches!(error, FileError::Cancelled));
    }

    #[test]
    fn helper_identity_read_matches_payload_snapshot() {
        let fixture = tempdir().unwrap();
        let path = fixture.path().join("payload");
        fs::write(&path, b"payload").unwrap();
        let metadata = fs::symlink_metadata(&path).unwrap();
        assert_eq!(
            super::super::catalog::inspect_trash_object(&path).unwrap(),
            trash_object_identity(&metadata)
        );
    }
}
