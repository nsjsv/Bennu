use std::path::PathBuf;

use tempfile::tempdir;

use super::SCOPE_ROWS_LIMIT;
use crate::database::{EntryStageProgress, IndexedEntryStageState, IndexedFile, SearchDatabase};
use crate::extractor::ExtractionStatus;
use crate::model::{
    MatchSource, SearchFileKind, SearchOrder, SearchQuery, SearchScope, SearchSortDirection,
    SearchSortField, SearchTextScope,
};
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

fn uses(plan: &[String], index: &str) -> bool {
    plan.iter().any(|step| step.contains(index))
}

/// 在 `/big/filler` 里放满 `SCOPE_ROWS_LIMIT` 个文件。
fn fill_big_folder(database: &SearchDatabase) {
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
    fill_big_folder(&database);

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

/// 只有一个字母时多半名字都对得上：顺着读整张表，不按名字索引的顺序逐行回表。
#[test]
fn a_single_letter_reads_the_table_in_order() {
    let database = database_with(&[("/docs/a.txt", ""), ("/docs/b.md", "")]);
    for terms in ["a", "a d"] {
        let plan = database.search_plan(&query(terms, None, true)).unwrap();
        assert!(
            plan.iter().any(|step| step == "SCAN f"),
            "{terms}: {plan:#?}"
        );
    }
    let plan = database.search_plan(&query("a tx", None, true)).unwrap();
    assert!(reads_the_name_index(&plan), "{plan:#?}");
    assert_eq!(
        found(&database, &query("a", None, true)),
        paths(&["/docs/a.txt"])
    );
}

/// 只有筛选条件时：小文件夹只看它自己的行；大文件夹从最近改的往回看，凑满一页就停，不先把整个
/// 文件夹的行号收齐。
#[test]
fn filters_alone_read_as_little_as_the_folder_allows() {
    let database = database_with(&[
        ("/big/report.pdf", ""),
        ("/elsewhere/out.pdf", ""),
        ("/small/note.pdf", ""),
        ("/small/note.txt", ""),
    ]);
    fill_big_folder(&database);
    let pdf_in = |folder| {
        let mut query = query("", Some(folder), true);
        query.filters.extensions = vec!["pdf".to_owned()];
        query
    };

    let small = database.search_plan(&pdf_in("/small")).unwrap();
    assert!(
        uses(&small, "LIST SUBQUERY") && !uses(&small, "files_visible_modified_name"),
        "{small:#?}"
    );
    let big = database.search_plan(&pdf_in("/big")).unwrap();
    assert!(
        uses(&big, "files_visible_modified_name")
            && !uses(&big, "LIST SUBQUERY")
            && !uses(&big, "TEMP B-TREE"),
        "{big:#?}"
    );
    assert_eq!(
        found(&database, &pdf_in("/small")),
        paths(&["/small/note.pdf"])
    );
    assert_eq!(
        found(&database, &pdf_in("/big")),
        paths(&["/big/report.pdf"])
    );
}

/// 旧库下次打开就补上名字索引；少了哪个，打开时的校验都不让用。
#[test]
fn the_name_indexes_are_built_on_open_and_required() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("search.sqlite");
    for index in ["files_visible_search_name", "files_visible_han_name"] {
        let database = SearchDatabase::open(&path).unwrap();
        assert!(database.verify_search_storage_schema().is_ok());
        database
            .connection
            .execute_batch(&format!("DROP INDEX {index}"))
            .unwrap();
        assert!(database.verify_search_storage_schema().is_err(), "{index}");
    }
    let reopened = SearchDatabase::open(&path).unwrap();
    assert!(reopened.verify_search_storage_schema().is_ok());
}

/// 拼音对得上的汉字名字，全局、文件夹里、只搜名字、按字段排都找得到，和别的词、筛选一起也行；
/// 字面上也对得上的只出来一次。
#[test]
fn chinese_names_are_found_by_pinyin() {
    let database = database_with(&[
        ("/docs/下载.txt", "nothing"),
        ("/docs/下載清單.md", "budget 2024"),
        ("/docs/xiazai-下载.txt", ""),
        ("/docs/notes.txt", "xiazai inside"),
        ("/docs/report.txt", ""),
        ("/other/下载", ""),
    ]);
    let everything_spelled = paths(&[
        "/docs/xiazai-下载.txt",
        "/docs/下載清單.md",
        "/docs/下载.txt",
        "/other/下载",
    ]);
    let names_only = |mut query: SearchQuery| {
        query.text_scope = SearchTextScope::NameOnly;
        query
    };
    for typed in ["xiazai", "xiaz", "xz", "XiaZai"] {
        let mut hits = found(&database, &names_only(query(typed, None, true)));
        hits.sort();
        assert_eq!(hits, everything_spelled, "{typed}");
    }
    assert!(found(&database, &query("xiazai", None, true)).contains(&"/docs/notes.txt".into()));
    assert_eq!(
        found(&database, &query("xiazai budget", None, true)),
        paths(&["/docs/下載清單.md"]),
        "一个词在名字里读得出，一个词在正文里"
    );
    assert_eq!(
        found(&database, &query("xz", Some("/other"), true)),
        paths(&["/other/下载"])
    );
    let mut by_name = names_only(query("xiazai", None, true));
    by_name.order = SearchOrder::Field {
        field: SearchSortField::Name,
        direction: SearchSortDirection::Ascending,
        directories_first: false,
    };
    by_name.filters.extensions = vec!["txt".to_owned()];
    assert_eq!(
        found(&database, &by_name),
        paths(&["/docs/xiazai-下载.txt", "/docs/下载.txt"])
    );
    let batch = database
        .search(&query("xiaz", None, true), &QueryState::default())
        .unwrap();
    assert!(batch
        .hits
        .iter()
        .all(|hit| hit.match_source == MatchSource::Name && hit.snippet.is_none()));
}
