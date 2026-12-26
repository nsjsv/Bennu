//! 按文件夹、种类、时间、扩展名、大小、标签筛。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::database::SearchDatabase;
use crate::model::{
    MimePattern, SearchEntryTypeRule, SearchFileKind, SearchQuery, SearchScope, SizeRange,
    TimeRange,
};
use crate::query_state::QueryState;

use super::indexed_file;

#[test]
fn filters_by_directory_and_kind() {
    let database = SearchDatabase::in_memory().unwrap();
    database
        .upsert_file(&indexed_file("/tmp/a/notes.txt", "notes.txt", "alpha"))
        .unwrap();
    database
        .upsert_file(&indexed_file("/tmp/b/notes.txt", "notes.txt", "alpha"))
        .unwrap();
    let mut query = SearchQuery::global(1, "alpha");
    query.scope = SearchScope::Directory(Path::new("/tmp/a").to_path_buf());
    query.filters.entry_type_rules = vec![SearchEntryTypeRule::Kind(SearchFileKind::File)];

    let batch = database.search(&query, &QueryState::default()).unwrap();

    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].path, Path::new("/tmp/a/notes.txt"));
}

#[test]
fn recursive_scope_treats_wildcards_and_case_as_literal_path_components() {
    let database = SearchDatabase::in_memory().unwrap();
    for path in [
        "/tmp/a%/inside-percent.txt",
        "/tmp/ax/outside-percent.txt",
        "/tmp/a_/inside-underscore.txt",
        "/tmp/ab/outside-underscore.txt",
        "/tmp/Case/inside-case.txt",
        "/tmp/case/outside-case.txt",
    ] {
        database
            .upsert_file(&indexed_file(
                path,
                Path::new(path).file_name().unwrap().to_str().unwrap(),
                "alpha",
            ))
            .unwrap();
    }

    for (scope, expected_path) in [
        ("/tmp/a%", "/tmp/a%/inside-percent.txt"),
        ("/tmp/a_", "/tmp/a_/inside-underscore.txt"),
        ("/tmp/Case", "/tmp/Case/inside-case.txt"),
    ] {
        let mut query = SearchQuery::global(1, "alpha");
        query.scope = SearchScope::Directory(Path::new(scope).to_path_buf());
        let batch = database.search(&query, &QueryState::default()).unwrap();
        assert_eq!(batch.hits.len(), 1, "scope {scope}");
        assert_eq!(batch.hits[0].path, Path::new(expected_path));
    }
}

#[test]
fn recursive_scope_includes_only_what_is_under_the_directory() {
    let database = SearchDatabase::in_memory().unwrap();
    for path in [
        "/tmp/范围",
        "/tmp/范围/inside.txt",
        "/tmp/范围/deeper/nested.txt",
        "/tmp/范围-other/sibling.txt",
        "/tmp/范围0/other-prefix.txt",
    ] {
        database
            .upsert_file(&indexed_file(
                path,
                Path::new(path).file_name().unwrap().to_str().unwrap(),
                "alpha",
            ))
            .unwrap();
    }

    let mut directory_query = SearchQuery::global(1, "");
    directory_query.scope = SearchScope::Directory(Path::new("/tmp/范围").to_path_buf());
    let directory_paths = database
        .search(&directory_query, &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.path)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        directory_paths,
        [
            Path::new("/tmp/范围/inside.txt").to_path_buf(),
            Path::new("/tmp/范围/deeper/nested.txt").to_path_buf(),
        ]
        .into_iter()
        .collect()
    );

    let mut root_query = SearchQuery::global(2, "");
    root_query.scope = SearchScope::Directory(Path::new("/").to_path_buf());
    assert_eq!(
        database
            .search(&root_query, &QueryState::default())
            .unwrap()
            .hits
            .len(),
        5
    );
}

#[test]
fn filters_by_time_range() {
    let database = SearchDatabase::in_memory().unwrap();
    let mut old = indexed_file("/tmp/old.txt", "old.txt", "alpha");
    old.modified_ms = Some(10);
    let mut new = indexed_file("/tmp/new.txt", "new.txt", "alpha");
    new.modified_ms = Some(30);
    let mut missing = indexed_file("/tmp/missing.txt", "missing.txt", "alpha");
    missing.modified_ms = None;
    database.upsert_file(&old).unwrap();
    database.upsert_file(&new).unwrap();
    database.upsert_file(&missing).unwrap();
    let mut query = SearchQuery::global(1, "alpha");
    query.filters.modified = Some(TimeRange {
        start_ms: 20,
        end_ms: 40,
    });

    let batch = database.search(&query, &QueryState::default()).unwrap();

    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].path, Path::new("/tmp/new.txt"));
}

#[test]
fn entry_type_rules_are_or_with_each_other_and_and_with_other_filters() {
    let database = SearchDatabase::in_memory().unwrap();
    for (path, mime_type, modified_ms, kind) in [
        ("/tmp/image.png", "image/png", 30, SearchFileKind::File),
        ("/tmp/vector.svg", "image/svg+xml", 10, SearchFileKind::File),
        (
            "/tmp/report.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            35,
            SearchFileKind::File,
        ),
        (
            "/tmp/image-directory",
            "image/png",
            30,
            SearchFileKind::Directory,
        ),
    ] {
        let mut file = indexed_file(
            path,
            Path::new(path).file_name().unwrap().to_str().unwrap(),
            "",
        );
        file.mime_type = Some(mime_type.to_owned());
        file.modified_ms = Some(modified_ms);
        file.kind = kind;
        database.upsert_file(&file).unwrap();
    }
    let mut query = SearchQuery::global(1, "");
    query.filters.entry_type_rules = vec![
        SearchEntryTypeRule::Kind(SearchFileKind::Directory),
        SearchEntryTypeRule::Mime(MimePattern::Prefix("image/".to_owned())),
        SearchEntryTypeRule::Mime(MimePattern::Prefix(
            "application/vnd.openxmlformats-officedocument.".to_owned(),
        )),
    ];
    query.filters.modified = Some(TimeRange {
        start_ms: 20,
        end_ms: 40,
    });

    let paths = database
        .search(&query, &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.path)
        .collect::<BTreeSet<_>>();

    assert_eq!(
        paths,
        BTreeSet::from([
            Path::new("/tmp/image.png").to_path_buf(),
            Path::new("/tmp/image-directory").to_path_buf(),
            Path::new("/tmp/report.docx").to_path_buf(),
        ])
    );
}

#[test]
fn extension_filters_or_within_themselves_and_exclude_directories() {
    let database = SearchDatabase::in_memory().unwrap();
    for (path, display_name, kind) in [
        ("/tmp/report.PDF", "report.PDF", SearchFileKind::File),
        ("/tmp/notes.Md", "notes.Md", SearchFileKind::File),
        ("/tmp/photo.jpg", "photo.jpg", SearchFileKind::File),
        (
            "/tmp/archive.tar.gz",
            "archive.tar.gz",
            SearchFileKind::File,
        ),
        ("/tmp/folder.pdf", "folder.pdf", SearchFileKind::Directory),
    ] {
        let mut file = indexed_file(path, display_name, "");
        file.kind = kind;
        database.upsert_file(&file).unwrap();
    }
    let mut query = SearchQuery::global(1, "");
    query.filters.extensions = vec!["pdf".to_owned(), "md".to_owned()];

    let paths = database
        .search(&query, &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.path)
        .collect::<BTreeSet<_>>();

    assert_eq!(
        paths,
        BTreeSet::from([
            Path::new("/tmp/report.PDF").to_path_buf(),
            Path::new("/tmp/notes.Md").to_path_buf(),
        ])
    );
}

#[test]
fn extension_filters_and_with_text_terms_and_time_ranges() {
    let database = SearchDatabase::in_memory().unwrap();
    for (path, content, modified_ms) in [
        ("/tmp/match.pdf", "alpha", 30),
        ("/tmp/wrong-ext.pdf", "beta", 30),
        ("/tmp/wrong-time.txt", "alpha", 10),
    ] {
        let mut file = indexed_file(
            path,
            Path::new(path).file_name().unwrap().to_str().unwrap(),
            content,
        );
        file.modified_ms = Some(modified_ms);
        database.upsert_file(&file).unwrap();
    }
    let mut query = SearchQuery::global(1, "alpha");
    query.filters.extensions = vec!["pdf".to_owned()];
    query.filters.modified = Some(TimeRange {
        start_ms: 20,
        end_ms: 40,
    });

    let batch = database.search(&query, &QueryState::default()).unwrap();

    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].path, Path::new("/tmp/match.pdf"));
}

#[test]
fn size_filters_apply_half_open_bounds_and_exempt_directories() {
    let database = SearchDatabase::in_memory().unwrap();
    let kb = 1024_u64;
    let mb = kb * kb;
    let gb = mb * kb;
    for (size, name) in [
        (0, "zero.bin"),
        (1, "one.bin"),
        (16 * kb - 1, "tiny-last.bin"),
        (16 * kb, "small-first.bin"),
        (mb - 1, "small-last.bin"),
        (mb, "medium-first.bin"),
        (128 * mb - 1, "medium-last.bin"),
        (128 * mb, "large-first.bin"),
        (gb - 1, "large-last.bin"),
        (gb, "huge-first.bin"),
        (4 * gb - 1, "huge-last.bin"),
        (4 * gb, "gigantic-first.bin"),
        (4 * gb + 1, "gigantic-last.bin"),
    ] {
        let mut file = indexed_file(&format!("/tmp/{name}"), name, "");
        file.size = size;
        database.upsert_file(&file).unwrap();
    }
    // 目录 size 为 0：任何档位（包括 >= 4 GB）都不得把它排除。
    let mut directory = indexed_file("/tmp/size-folder", "size-folder", "");
    directory.kind = SearchFileKind::Directory;
    database.upsert_file(&directory).unwrap();

    let preset_hits = [
        (
            SizeRange {
                min_bytes: 0,
                max_bytes: Some(1),
            },
            vec!["zero.bin"],
        ),
        (
            SizeRange {
                min_bytes: 0,
                max_bytes: Some(16 * kb),
            },
            vec!["tiny-last.bin", "one.bin", "zero.bin"],
        ),
        (
            SizeRange {
                min_bytes: 16 * kb,
                max_bytes: Some(mb),
            },
            vec!["small-first.bin", "small-last.bin"],
        ),
        (
            SizeRange {
                min_bytes: mb,
                max_bytes: Some(128 * mb),
            },
            vec!["medium-first.bin", "medium-last.bin"],
        ),
        (
            SizeRange {
                min_bytes: 128 * mb,
                max_bytes: Some(gb),
            },
            vec!["large-first.bin", "large-last.bin"],
        ),
        (
            SizeRange {
                min_bytes: gb,
                max_bytes: Some(4 * gb),
            },
            vec!["huge-first.bin", "huge-last.bin"],
        ),
        (
            SizeRange {
                min_bytes: 4 * gb,
                max_bytes: None,
            },
            vec!["gigantic-first.bin", "gigantic-last.bin"],
        ),
    ];
    for (range, expected_files) in preset_hits {
        let mut query = SearchQuery::global(1, "");
        query.filters.size = Some(range);

        let mut names = database
            .search(&query, &QueryState::default())
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| hit.display_name)
            .collect::<BTreeSet<_>>();
        // 目录永不被大小条件排除。
        assert!(
            names.remove("size-folder"),
            "directory exempted for {range:?}"
        );
        assert_eq!(
            names,
            expected_files
                .into_iter()
                .map(str::to_owned)
                .collect::<BTreeSet<_>>(),
            "unexpected hits for {range:?}"
        );
    }
}

#[test]
fn size_filter_combines_with_terms_extensions_and_directories_stay_exempt() {
    let database = SearchDatabase::in_memory().unwrap();
    for (name, content, kind) in [
        ("match.pdf", "alpha", SearchFileKind::File),
        ("wrong-size.pdf", "", SearchFileKind::File),
        ("wrong-ext.txt", "alpha", SearchFileKind::File),
    ] {
        let mut file = indexed_file(&format!("/tmp/{name}"), name, content);
        file.kind = kind;
        database.upsert_file(&file).unwrap();
    }
    let mut query = SearchQuery::global(1, "alpha");
    query.filters.extensions = vec!["pdf".to_owned()];
    query.filters.size = Some(SizeRange {
        min_bytes: 3,
        max_bytes: None,
    });

    let names = database
        .search(&query, &QueryState::default())
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.display_name)
        .collect::<Vec<_>>();

    assert_eq!(names, vec!["match.pdf".to_owned()]);
}

/// 只按标签找（没有搜索词）时从只收带标签条目的部分索引出发：带标签的通常只有几百个，
/// 扫全部 50 万行会慢上千倍。
#[test]
fn a_tag_filter_without_terms_reads_only_tagged_rows() {
    let database = SearchDatabase::in_memory().unwrap();
    let mut tagged = indexed_file("/workspace/invoice.pdf", "invoice.pdf", "");
    tagged.tags = vec![file_core::Tag {
        name: file_core::TagName::parse("发票").unwrap(),
        color: file_core::TagColor::Gray,
    }];
    database.upsert_file(&tagged).unwrap();
    database
        .upsert_file(&indexed_file("/workspace/plain.txt", "plain.txt", ""))
        .unwrap();
    for scope in [
        SearchScope::Global,
        SearchScope::Directory(PathBuf::from("/workspace")),
    ] {
        let mut query = SearchQuery::global(1, "");
        query.scope = scope;
        query.filters.required_tags = vec![crate::model::TagFilter {
            name: "发票".to_owned(),
            color: None,
        }];

        let plan = database.search_plan(&query).unwrap();

        assert!(
            plan.iter()
                .any(|step| step.contains("USING INDEX files_tagged")),
            "the tag filter scans more than the tagged rows: {plan:#?}"
        );
        assert_eq!(
            database
                .search(&query, &QueryState::default())
                .unwrap()
                .hits
                .len(),
            1
        );
    }
}
