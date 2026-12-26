use std::path::Path;
use std::time::{Duration, Instant};

use tempfile::tempdir;

use super::*;
use crate::database::{EntryStageProgress, IndexedEntryStageState, IndexedFile};
use crate::model::SearchFileKind;
use crate::SearchPathPreferences;

#[test]
fn initialization_keeps_an_existing_effective_snapshot() {
    let directory = tempdir().unwrap();
    let database = SearchDatabase::open(&directory.path().join("search.sqlite")).unwrap();
    let first = VersionedSearchPathPreferences {
        revision: 3,
        preferences: SearchPathPreferences {
            custom_roots: vec![PathBuf::from("/data")],
            exclusions: Vec::new(),
            ..Default::default()
        },
    };
    let later_default = VersionedSearchPathPreferences {
        revision: 0,
        preferences: SearchPathPreferences::default(),
    };

    assert_eq!(
        database
            .initialize_search_path_configuration(&first)
            .unwrap(),
        first
    );
    assert_eq!(
        database
            .initialize_search_path_configuration(&later_default)
            .unwrap(),
        first
    );
}

fn note(path: &str, content: Option<&str>, extraction_status: ExtractionStatus) -> IndexedFile {
    let path = PathBuf::from(path);
    IndexedFile {
        parent_path: path.parent().unwrap().to_path_buf(),
        display_name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
        kind: SearchFileKind::File,
        size: 6,
        modified_ms: Some(1),
        accessed_ms: None,
        created_ms: None,
        mime_type: Some("text/plain".to_owned()),
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: if extraction_status == ExtractionStatus::Indexed {
                EntryStageProgress::Complete
            } else {
                EntryStageProgress::Skipped
            },
        },
        content: content.map(str::to_owned),
        extraction_status,
        mtime_ns: Some(1),
        ctime_ns: Some(1),
        tags: Vec::new(),
    }
}

fn content_stages(database: &SearchDatabase) -> Vec<(String, String, Option<i64>)> {
    database
        .connection
        .prepare(
            "SELECT path, content_stage_state, content_cooldown_until_ms
                 FROM files ORDER BY path",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                String::from_utf8(row.get::<_, Vec<u8>>(0)?).unwrap(),
                row.get(1)?,
                row.get(2)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn switching_content_indexing_requeues_only_the_files_whose_content_no_longer_matches() {
    let directory = tempdir().unwrap();
    let database = SearchDatabase::open(&directory.path().join("search.sqlite")).unwrap();
    database
        .initialize_search_path_configuration(&VersionedSearchPathPreferences {
            revision: 0,
            preferences: SearchPathPreferences::default(),
        })
        .unwrap();
    database
        .upsert_file(&note(
            "/home/read.txt",
            Some("needle"),
            ExtractionStatus::Indexed,
        ))
        .unwrap();
    database
        .upsert_file(&note("/home/skipped.txt", None, ExtractionStatus::Disabled))
        .unwrap();
    database
        .upsert_file(&note(
            "/home/binary.txt",
            None,
            ExtractionStatus::Unsupported,
        ))
        .unwrap();
    let switch_to = |revision, content_indexing_enabled| {
        let preferences = SearchPathPreferences {
            content_indexing_enabled,
            ..Default::default()
        };
        let policy = SearchPathPolicy::new(PathBuf::from("/home"), preferences.clone()).unwrap();
        database
            .apply_search_path_transition(&SearchPathTransition {
                effective: VersionedSearchPathPreferences {
                    revision,
                    preferences,
                },
                policy: policy.clone(),
                mounts: vec![SearchRootMount {
                    root_path: PathBuf::from("/home"),
                    mount_point: PathBuf::from("/"),
                    device: None,
                }],
                unavailable_roots: Vec::new(),
                removed_roots: Vec::new(),
                affected_scopes: Vec::new(),
            })
            .unwrap();
    };
    let untouched = content_stages(&database);
    assert!(untouched[1].2.is_some(), "indexed text starts a cooldown");

    switch_to(1, true);
    assert_eq!(content_stages(&database), untouched);

    switch_to(2, false);
    assert_eq!(
        content_stages(&database),
        [
            ("/home/binary.txt".to_owned(), "skipped".to_owned(), None),
            ("/home/read.txt".to_owned(), "pending".to_owned(), None),
            ("/home/skipped.txt".to_owned(), "skipped".to_owned(), None),
        ]
    );

    switch_to(3, true);
    assert_eq!(content_stages(&database)[2].1, "pending");
}

#[test]
#[ignore = "100k-row release performance gate"]
fn narrow_policy_transition_stays_below_three_seconds_on_a_100k_index() {
    let directory = tempdir().unwrap();
    let mut database = SearchDatabase::open(&directory.path().join("search.sqlite")).unwrap();
    let initial = VersionedSearchPathPreferences {
        revision: 0,
        preferences: SearchPathPreferences::default(),
    };
    database
        .initialize_search_path_configuration(&initial)
        .unwrap();
    let transaction = database.connection.transaction().unwrap();
    {
        let mut insert = transaction
            .prepare(
                "INSERT INTO files(
                         path, parent_path, display_name, kind, size, content_status
                     ) VALUES (?1, ?2, ?3, 'file', 1, 'not_indexed')",
            )
            .unwrap();
        for index in 0..100_000 {
            let parent = if index < 100 {
                Path::new("/home/private")
            } else {
                Path::new("/home/bulk")
            };
            let name = format!("entry-{index:06}.txt");
            insert
                .execute(params![
                    storage_bytes(&parent.join(&name)),
                    storage_bytes(parent),
                    name
                ])
                .unwrap();
        }
    }
    transaction.commit().unwrap();

    let preferences = SearchPathPreferences {
        custom_roots: Vec::new(),
        exclusions: vec![PathBuf::from("/home/private")],
        ..Default::default()
    };
    let policy = SearchPathPolicy::new(PathBuf::from("/home"), preferences.clone()).unwrap();
    let started = Instant::now();
    database
        .apply_search_path_transition(&SearchPathTransition {
            effective: VersionedSearchPathPreferences {
                revision: 1,
                preferences,
            },
            policy: policy.clone(),
            mounts: vec![SearchRootMount {
                root_path: PathBuf::from("/home"),
                mount_point: PathBuf::from("/"),
                device: None,
            }],
            unavailable_roots: Vec::new(),
            removed_roots: Vec::new(),
            affected_scopes: vec![PathBuf::from("/home/private")],
        })
        .unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(3),
        "transition took {elapsed:?}"
    );
    assert_eq!(
        database
            .connection
            .query_row("SELECT COUNT(*) FROM files", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        99_900
    );
}

#[test]
fn transition_purges_only_paths_outside_the_new_deepest_policy_and_rolls_back_atomically() {
    let directory = tempdir().unwrap();
    let database = SearchDatabase::open(&directory.path().join("search.sqlite")).unwrap();
    let initial = VersionedSearchPathPreferences {
        revision: 0,
        preferences: SearchPathPreferences::default(),
    };
    database
        .initialize_search_path_configuration(&initial)
        .unwrap();

    let paths = [
        "/home/keep.txt",
        "/home/private/drop.txt",
        "/home/private/reinclude/keep.txt",
        "/outside/not-in-diff.txt",
    ];
    for (index, path) in paths.iter().enumerate() {
        let path = PathBuf::from(path);
        let rowid = database
            .connection
            .query_row(
                "INSERT INTO files(
                         path, parent_path, display_name, kind, size, content_status
                     ) VALUES (?1, ?2, ?3, 'file', 1, 'not_requested')
                     RETURNING rowid",
                params![
                    storage_bytes(&path),
                    storage_bytes(path.parent().unwrap()),
                    format!("file-{index}.txt"),
                ],
                |row| row.get::<_, i64>(0),
            )
            .unwrap();
        database
            .connection
            .execute(
                "INSERT INTO file_search_fts(rowid, name, content)
                     VALUES (?1, ?2, ?3)",
                params![rowid, format!("file-{index}.txt"), "content"],
            )
            .unwrap();
        database
            .connection
            .execute(
                "INSERT INTO file_search_snippets(file_rowid, preview)
                     VALUES (?1, 'content')",
                [rowid],
            )
            .unwrap();
    }
    let private = PathBuf::from("/home/private");
    let reinclude = PathBuf::from("/home/private/reinclude");
    for directory_path in [&private, &reinclude] {
        database
            .connection
            .execute(
                "INSERT INTO directory_snapshots(path, parent_path, root_path, mtime_ns, ctime_ns)
                     VALUES (?1, ?2, ?3, 1, 1)",
                params![
                    storage_bytes(directory_path),
                    storage_bytes(directory_path.parent().unwrap()),
                    storage_bytes(Path::new("/home")),
                ],
            )
            .unwrap();
    }

    let new_preferences = SearchPathPreferences {
        custom_roots: vec![PathBuf::from("/home/private/reinclude")],
        exclusions: vec![PathBuf::from("/home/private")],
        ..Default::default()
    };
    let policy = SearchPathPolicy::new(PathBuf::from("/home"), new_preferences.clone()).unwrap();
    let effective = VersionedSearchPathPreferences {
        revision: 1,
        preferences: new_preferences,
    };
    database
        .apply_search_path_transition(&SearchPathTransition {
            effective: effective.clone(),
            policy: policy.clone(),
            mounts: vec![SearchRootMount {
                root_path: PathBuf::from("/home"),
                mount_point: PathBuf::from("/"),
                device: None,
            }],
            unavailable_roots: Vec::new(),
            removed_roots: Vec::new(),
            affected_scopes: vec![PathBuf::from("/home/private")],
        })
        .unwrap();

    assert!(database
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1)",
            [storage_bytes(Path::new("/home/keep.txt"))],
            |row| row.get::<_, bool>(0),
        )
        .unwrap());
    assert!(!database
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1)",
            [storage_bytes(Path::new("/home/private/drop.txt"))],
            |row| row.get::<_, bool>(0),
        )
        .unwrap());
    assert!(database
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1)",
            [storage_bytes(Path::new("/home/private/reinclude/keep.txt"))],
            |row| row.get::<_, bool>(0),
        )
        .unwrap());
    assert!(database
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1)",
            [storage_bytes(Path::new("/outside/not-in-diff.txt"))],
            |row| row.get::<_, bool>(0),
        )
        .unwrap());
    assert!(!database
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM directory_snapshots WHERE path = ?1)",
            [storage_bytes(&private)],
            |row| row.get::<_, bool>(0),
        )
        .unwrap());
    let stored_owner = database
        .connection
        .query_row(
            "SELECT root_path FROM directory_snapshots WHERE path = ?1",
            [storage_bytes(&reinclude)],
            |row| row.get::<_, Vec<u8>>(0),
        )
        .unwrap();
    assert_eq!(path_from_storage(stored_owner), reinclude);
    assert_eq!(database.read_search_root_mounts().unwrap().len(), 1);

    let duplicate_mounts = vec![
        SearchRootMount {
            root_path: PathBuf::from("/new"),
            mount_point: PathBuf::from("/"),
            device: None,
        },
        SearchRootMount {
            root_path: PathBuf::from("/new"),
            mount_point: PathBuf::from("/"),
            device: None,
        },
    ];
    assert!(database
        .apply_search_path_transition(&SearchPathTransition {
            effective: VersionedSearchPathPreferences {
                revision: 2,
                preferences: SearchPathPreferences::default(),
            },
            policy: SearchPathPolicy::new(PathBuf::from("/home"), SearchPathPreferences::default())
                .unwrap(),
            mounts: duplicate_mounts.clone(),
            unavailable_roots: Vec::new(),
            removed_roots: Vec::new(),
            affected_scopes: Vec::new(),
        })
        .is_err());
    assert_eq!(
        database
            .read_search_path_configuration()
            .unwrap()
            .unwrap()
            .revision,
        1
    );
    assert!(database
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1)",
            [storage_bytes(Path::new("/home/keep.txt"))],
            |row| row.get::<_, bool>(0),
        )
        .unwrap());
}
