use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use crate::extractor::ExtractionStatus;
use crate::model::{SearchFileKind, SearchMatchMode, SearchQuery, SearchScope, SearchTextScope};
use crate::query_state::QueryState;

use super::{
    DirectorySignature, DirectorySnapshot, EntryObservationState, EntryStageProgress,
    IndexedEntryStageState, IndexedFile, SearchDatabase,
};

fn indexed_file(path: PathBuf, content: &str) -> IndexedFile {
    IndexedFile {
        parent_path: path.parent().unwrap().to_path_buf(),
        path,
        display_name: "note.txt".to_owned(),
        kind: SearchFileKind::File,
        size: content.len() as u64,
        modified_ms: Some(1),
        accessed_ms: None,
        created_ms: None,
        mime_type: Some("text/plain".to_owned()),
        stage_state: IndexedEntryStageState {
            metadata: EntryStageProgress::Complete,
            content: EntryStageProgress::Complete,
        },
        content: Some(content.to_owned()),
        extraction_status: ExtractionStatus::Indexed,
        mtime_ns: Some(1),
        ctime_ns: Some(1),
        tags: Vec::new(),
    }
}

#[test]
fn non_utf8_paths_with_the_same_lossy_text_keep_independent_identity() {
    let database = SearchDatabase::in_memory().unwrap();
    let first_root = PathBuf::from(OsString::from_vec(b"/tmp/\x80".to_vec()));
    let second_root = PathBuf::from(OsString::from_vec(b"/tmp/\x81".to_vec()));
    assert_eq!(first_root.to_string_lossy(), second_root.to_string_lossy());

    let first_path = first_root.join("note.txt");
    let second_path = second_root.join("note.txt");
    database
        .upsert_file(&indexed_file(first_path.clone(), "shared needle"))
        .unwrap();
    database
        .upsert_file(&indexed_file(second_path.clone(), "shared needle"))
        .unwrap();
    for root in [&first_root, &second_root] {
        database
            .upsert_directory_snapshot(&DirectorySnapshot {
                path: root.clone(),
                parent_path: PathBuf::from("/tmp"),
                root_path: root.clone(),
                signature: DirectorySignature {
                    mtime_ns: 1,
                    ctime_ns: 1,
                },
                observation_state: EntryObservationState::Observable,
            })
            .unwrap();
    }

    let indexed_paths = database
        .search(&SearchQuery::global(1, "needle"), &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.path)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        indexed_paths,
        BTreeSet::from([first_path.clone(), second_path.clone()])
    );
    assert!(database.entry_stage_state(&first_path).unwrap().is_some());
    assert!(database.entry_stage_state(&second_path).unwrap().is_some());

    assert!(database.mark_scope_inaccessible(&first_root).unwrap());
    assert_eq!(
        database
            .search(&SearchQuery::global(2, "needle"), &QueryState::default())
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| hit.path)
            .collect::<Vec<_>>(),
        vec![second_path.clone()]
    );

    database.delete_scope(&first_root, &[]).unwrap();

    assert!(database.entry_stage_state(&first_path).unwrap().is_none());
    assert!(database.entry_stage_state(&second_path).unwrap().is_some());
    assert!(database.directory_snapshot(&first_root).unwrap().is_none());
    assert!(database.directory_snapshot(&second_root).unwrap().is_some());
    assert_eq!(
        database
            .search(&SearchQuery::global(3, "needle"), &QueryState::default())
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| hit.path)
            .collect::<Vec<_>>(),
        vec![second_path]
    );
}

#[test]
fn recursive_non_utf8_scope_uses_raw_component_boundaries() {
    let database = SearchDatabase::in_memory().unwrap();
    let scope = PathBuf::from(OsString::from_vec(b"/tmp/\x80".to_vec()));
    let direct_child = scope.join("direct.txt");
    let nested_child = scope.join("nested").join("deep.txt");
    let prefix_sibling = PathBuf::from(OsString::from_vec(b"/tmp/\x80-other/note.txt".to_vec()));
    let lossy_sibling = PathBuf::from(OsString::from_vec(b"/tmp/\x81/note.txt".to_vec()));
    for path in [
        &direct_child,
        &nested_child,
        &prefix_sibling,
        &lossy_sibling,
    ] {
        database
            .upsert_file(&indexed_file(path.clone(), ""))
            .unwrap();
    }
    let nested_directory = scope.join("nested");
    let prefix_directory = prefix_sibling.parent().unwrap().to_path_buf();
    let lossy_directory = lossy_sibling.parent().unwrap().to_path_buf();
    for (path, parent_path, root_path) in [
        (scope.clone(), PathBuf::from("/tmp"), scope.clone()),
        (nested_directory.clone(), scope.clone(), scope.clone()),
        (
            prefix_directory.clone(),
            PathBuf::from("/tmp"),
            prefix_directory,
        ),
        (
            lossy_directory.clone(),
            PathBuf::from("/tmp"),
            lossy_directory,
        ),
    ] {
        database
            .upsert_directory_snapshot(&DirectorySnapshot {
                path,
                parent_path,
                root_path,
                signature: DirectorySignature {
                    mtime_ns: 1,
                    ctime_ns: 1,
                },
                observation_state: EntryObservationState::Observable,
            })
            .unwrap();
    }
    let query = SearchQuery {
        query_id: 1,
        terms: String::new(),
        text_scope: SearchTextScope::NameAndContent,
        match_mode: SearchMatchMode::Plain,
        scope: SearchScope::Directory(scope.clone()),
        recursive: true,
        filters: Default::default(),
        order: file_search::SearchOrder::Relevance,
        limit: 100,
        cursor: None,
    };

    let paths = database
        .search(&query, &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.path)
        .collect::<BTreeSet<_>>();

    assert_eq!(
        paths,
        BTreeSet::from([direct_child.clone(), nested_child.clone()])
    );
    assert_eq!(
        database
            .known_files_page(&scope, None, 128)
            .unwrap()
            .into_iter()
            .map(|entry| entry.path)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([direct_child.clone(), nested_child])
    );
    assert_eq!(
        database
            .directory_snapshots_page(&scope, None, 128)
            .unwrap()
            .into_iter()
            .map(|known| known.snapshot.path)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([scope.clone(), nested_directory.clone()])
    );
    assert_eq!(
        database
            .direct_children_page(&scope, None, 128)
            .unwrap()
            .into_iter()
            .map(|entry| entry.path)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([direct_child, nested_directory])
    );
}

/// 删一棵子树时留下里面别的搜索位置：位置本身、它下面的都留；名字只是以它开头的兄弟（排序夹在
/// 它和它的子路径之间）照删。
#[test]
fn deleting_a_scope_keeps_the_rows_of_roots_nested_inside_it() {
    let database = SearchDatabase::in_memory().unwrap();
    let scope = PathBuf::from("/home/me/.local");
    let nested_root = scope.join("share/app");
    let paths = [
        scope.join("stale.txt"),
        scope.join("share/app-backup/note.txt"),
        scope.join("share/app.txt"),
        nested_root.clone(),
        nested_root.join("note.txt"),
        nested_root.join("deep/note.txt"),
    ];
    for path in &paths {
        database
            .upsert_file(&indexed_file(path.clone(), "needle"))
            .unwrap();
    }

    database
        .delete_scope(&scope, std::slice::from_ref(&nested_root))
        .unwrap();

    let kept = paths
        .iter()
        .filter(|path| database.entry_stage_state(path).unwrap().is_some())
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(kept, paths[3..]);
}
