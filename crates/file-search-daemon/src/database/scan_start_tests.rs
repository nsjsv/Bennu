use std::path::{Path, PathBuf};

use tempfile::tempdir;

use super::SCOPE_ROWS_LIMIT;
use crate::database::{EntryStageProgress, IndexedEntryStageState, IndexedFile, SearchDatabase};
use crate::extractor::ExtractionStatus;
use crate::model::{SearchFileKind, SearchQuery, SearchScope};
use crate::query_state::QueryState;

fn indexed_file(path: &str, content: &str) -> IndexedFile {
    let path = PathBuf::from(path);
    IndexedFile {
        parent_path: path.parent().unwrap().to_path_buf(),
        display_name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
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

fn database_with(files: &[(&str, &str)]) -> SearchDatabase {
    let database = SearchDatabase::in_memory().unwrap();
    for (path, content) in files {
        database.upsert_file(&indexed_file(path, content)).unwrap();
    }
    database
}

fn query(terms: &str, scope: Option<&str>, recursive: bool) -> SearchQuery {
    let mut query = SearchQuery::global(1, terms);
    if let Some(directory) = scope {
        query.scope = SearchScope::Directory(PathBuf::from(directory));
    }
    query.recursive = recursive;
    query
}

fn found(database: &SearchDatabase, query: &SearchQuery) -> Vec<PathBuf> {
    let mut paths = database
        .search(query, &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.path)
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn paths(paths: &[&str]) -> Vec<PathBuf> {
    paths.iter().map(PathBuf::from).collect()
}

fn reads_the_name_index(plan: &[String]) -> bool {
    plan.iter()
        .any(|step| step.contains("USING INDEX files_visible_search_name"))
}

/// 1～2 个字的词全局搜：在名字索引上比（不读整张表），只在正文里有这个词的照样找得到。
#[test]
fn short_terms_compare_names_on_the_name_index() {
    let database = database_with(&[
        ("/docs/ab-report.txt", "quarterly"),
        ("/docs/notes.txt", "see ab below"),
        ("/docs/other.txt", "nothing here"),
        ("/pics/图片.png", ""),
    ]);

    let ab = query("ab", None, true);
    let plan = database.search_plan(&ab).unwrap();
    assert!(reads_the_name_index(&plan), "{plan:#?}");
    assert_eq!(
        found(&database, &ab),
        paths(&["/docs/ab-report.txt", "/docs/notes.txt"])
    );
    assert_eq!(
        found(&database, &query("图", None, true)),
        paths(&["/pics/图片.png"])
    );
}

/// 小文件夹里搜：按路径取出范围里的行，不从可见性索引把全部文件过一遍。
#[test]
fn a_small_folder_is_read_from_its_own_rows() {
    let database = database_with(&[
        ("/work/a/ab1.txt", ""),
        ("/work/a/sub/ab2.txt", ""),
        ("/work/b/ab3.txt", ""),
    ]);

    let recursive = query("ab", Some("/work/a"), true);
    let plan = database.search_plan(&recursive).unwrap();
    assert!(
        plan.iter().any(|step| step.contains("LIST SUBQUERY"))
            && !plan
                .iter()
                .any(|step| step.contains("files_visible_modified_name"))
            && !reads_the_name_index(&plan),
        "{plan:#?}"
    );
    assert_eq!(
        found(&database, &recursive),
        paths(&["/work/a/ab1.txt", "/work/a/sub/ab2.txt"])
    );
    assert_eq!(
        found(&database, &query("ab", Some("/work/a"), false)),
        paths(&["/work/a/ab1.txt"])
    );
}

/// 文件夹大了（不少于 `SCOPE_ROWS_LIMIT` 条）改从名字索引出发，范围逐行再看：范围外、
/// 不递归时更深的都不出来。
#[test]
fn a_big_folder_compares_names_on_the_name_index() {
    let database = database_with(&[
        ("/big/ab-direct.txt", ""),
        ("/big/deep/ab-deep.txt", ""),
        ("/elsewhere/ab-out.txt", ""),
    ]);
    database
        .connection
        .execute(
            "WITH RECURSIVE n(value) AS (
                SELECT 1 UNION ALL SELECT value + 1 FROM n WHERE value < ?
             )
             INSERT INTO files (path, parent_path, display_name, kind, size, content_status,
                                search_name)
             SELECT CAST('/big/filler/' || value AS BLOB), CAST('/big/filler' AS BLOB),
                    value, 'file', 0, 'indexed', value
             FROM n",
            [SCOPE_ROWS_LIMIT],
        )
        .unwrap();

    let recursive = query("ab", Some("/big"), true);
    let plan = database.search_plan(&recursive).unwrap();
    assert!(reads_the_name_index(&plan), "{plan:#?}");
    assert_eq!(
        found(&database, &recursive),
        paths(&["/big/ab-direct.txt", "/big/deep/ab-deep.txt"])
    );
    assert_eq!(
        found(&database, &query("ab", Some("/big"), false)),
        paths(&["/big/ab-direct.txt"])
    );
}

/// 旧库下次打开就补上名字索引；少了它，打开时的校验不让用。
#[test]
fn the_name_index_is_built_on_open_and_required() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("search.sqlite");
    let database = SearchDatabase::open(&path).unwrap();
    database
        .connection
        .execute_batch("DROP INDEX files_visible_search_name")
        .unwrap();
    assert!(database.verify_search_storage_schema().is_err());
    drop(database);

    let reopened = SearchDatabase::open(Path::new(&path)).unwrap();
    assert!(reopened.verify_search_storage_schema().is_ok());
}
