//! 标签进索引、文件夹进索引，以及它们对增量维护的影响。

use std::fs;
use std::path::Path;
use std::sync::Arc;

use rusqlite::Connection;
use tempfile::tempdir;

use crate::database::SearchDatabase;
use crate::model::{SearchEntryTypeRule, SearchFileKind, SearchQuery};
use crate::query_state::QueryState;
use file_core::{Tag, TagColor, TAGS_ATTRIBUTE, TAG_COLORS_ATTRIBUTE};

use super::tests::{config_for, writer_in};
use super::SearchIndexer;

fn search(db_dir: &tempfile::TempDir, query: &SearchQuery) -> Vec<crate::model::SearchHit> {
    SearchDatabase::open_read_only(&db_dir.path().join("search.sqlite"))
        .unwrap()
        .search(query, &QueryState::default())
        .unwrap()
        .hits
}

/// 只给名字：哪种颜色都算。
fn tagged(terms: &str, tags: &[&str]) -> SearchQuery {
    let mut query = SearchQuery::global(1, terms);
    query.filters.required_tags = tags
        .iter()
        .map(|tag| crate::model::TagFilter {
            name: (*tag).to_owned(),
            color: None,
        })
        .collect();
    query
}

fn tag(path: &Path, value: &str) {
    xattr::set(path, TAGS_ATTRIBUTE, value.as_bytes()).unwrap();
}

fn color(path: &Path, value: &str) {
    xattr::set(path, TAG_COLORS_ATTRIBUTE, value.as_bytes()).unwrap();
}

fn names(tags: &[Tag]) -> Vec<&str> {
    tags.iter().map(|tag| tag.name.as_str()).collect()
}

#[tokio::test]
async fn folders_are_found_by_name_and_the_root_itself_is_not() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    fs::create_dir_all(content.path().join("Projects/Archive")).unwrap();
    fs::write(content.path().join("Projects/plan.txt"), "x").unwrap();

    let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    let hits = search(&db_dir, &SearchQuery::global(1, "archive"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, SearchFileKind::Directory);
    assert_eq!(hits[0].path, content.path().join("Projects/Archive"));

    let mut folders = SearchQuery::global(2, "");
    folders.filters.entry_type_rules = vec![SearchEntryTypeRule::Kind(SearchFileKind::Directory)];
    let mut folder_paths = search(&db_dir, &folders)
        .into_iter()
        .map(|hit| hit.path)
        .collect::<Vec<_>>();
    folder_paths.sort();
    assert_eq!(
        folder_paths,
        [
            content.path().join("Projects"),
            content.path().join("Projects/Archive"),
        ]
    );

    // 在文件夹里搜：只有它下面的，没有它自己。
    let mut inside = SearchQuery::global(3, "");
    inside.scope = crate::model::SearchScope::Directory(content.path().join("Projects"));
    let mut inside_paths = search(&db_dir, &inside)
        .into_iter()
        .map(|hit| hit.path)
        .collect::<Vec<_>>();
    inside_paths.sort();
    assert_eq!(
        inside_paths,
        [
            content.path().join("Projects/Archive"),
            content.path().join("Projects/plan.txt"),
        ]
    );
}

#[tokio::test]
async fn a_deleted_folder_leaves_no_row_behind() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let folder = content.path().join("Drafts");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.txt"), "x").unwrap();
    let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    assert_eq!(search(&db_dir, &SearchQuery::global(1, "drafts")).len(), 1);

    fs::remove_dir_all(&folder).unwrap();
    indexer.rebuild_paths(vec![folder]).await.unwrap();

    assert!(search(&db_dir, &SearchQuery::global(2, "drafts")).is_empty());
}

#[tokio::test]
async fn tags_of_files_and_folders_are_indexed_and_returned_with_hits() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let invoice = content.path().join("invoice.pdf");
    let folder = content.path().join("Clients");
    fs::write(&invoice, "x").unwrap();
    fs::create_dir(&folder).unwrap();
    tag(&invoice, "工作,发票");
    tag(&folder, "工作");

    let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    let mut work = search(&db_dir, &tagged("", &["工作"]));
    work.sort_by(|left, right| left.path.cmp(&right.path));
    assert_eq!(
        work.iter().map(|hit| hit.path.clone()).collect::<Vec<_>>(),
        [folder.clone(), invoice.clone()]
    );
    assert_eq!(names(&work[1].tags), ["工作", "发票"]);
    let both = search(&db_dir, &tagged("", &["工作", "发票"]));
    assert_eq!(both.len(), 1);
    assert_eq!(both[0].path, invoice);
}

#[tokio::test]
async fn changing_only_the_tags_does_not_read_the_content_again() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let path = content.path().join("report.txt");
    fs::write(&path, "quarterly needle").unwrap();
    let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    tag(&path, "季度");
    let changed = indexer.rebuild_paths(vec![path.clone()]).await.unwrap();

    assert_eq!(changed.content_reads, 0);
    assert_eq!(changed.reindexed, 0);
    assert_eq!(changed.changed, 1);
    let hits = search(&db_dir, &tagged("needle", &["季度"]));
    assert_eq!(
        hits.len(),
        1,
        "content stays searchable and the tag is found"
    );
}

/// 升级前（schema 15）的索引：文件没读过标签，文件夹没有自己那一行，父目录索引按修改时间排。
/// 第一次启动核对补齐、换掉索引，不重读任何文件的内容；再启动一次什么都不写。
#[tokio::test]
async fn an_index_from_before_tags_is_completed_without_reading_content() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let folder = content.path().join("Clients");
    let file = folder.join("contract.txt");
    fs::create_dir(&folder).unwrap();
    fs::write(&file, "signed needle").unwrap();
    {
        let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
        indexer.rebuild().await.unwrap();
        indexer.writer().shutdown().unwrap();
    }
    let database_path = db_dir.path().join("search.sqlite");
    Connection::open(&database_path)
        .unwrap()
        .execute_batch(
            "DELETE FROM file_search_fts
                WHERE rowid IN (SELECT rowid FROM files WHERE kind = 'directory');
             DELETE FROM file_stage_state
                WHERE path IN (SELECT path FROM files WHERE kind = 'directory');
             DELETE FROM files WHERE kind = 'directory';
             DROP INDEX files_tagged;
             DROP INDEX files_child_files;
             CREATE INDEX files_parent_visible_modified_name
                ON files(parent_path, tombstoned, observation_state, modified_ms DESC, display_name);
             ALTER TABLE files DROP COLUMN tags;
             ALTER TABLE files DROP COLUMN tag_keys;
             PRAGMA user_version = 15;",
        )
        .unwrap();
    tag(&file, "合同");
    tag(&folder, "客户");

    let writer = Arc::new(crate::writer::IndexWriter::spawn(
        SearchDatabase::open(&database_path).unwrap(),
    ));
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    let upgraded = indexer.rebuild().await.unwrap();

    assert_eq!(upgraded.content_reads, 0);
    assert_eq!(upgraded.reindexed, 0);
    assert_eq!(search(&db_dir, &tagged("needle", &["合同"])).len(), 1);
    let clients = search(&db_dir, &tagged("", &["客户"]));
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0].path, folder);

    let indexes = Connection::open(&database_path)
        .unwrap()
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'index' AND name LIKE 'files_%'")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(
        indexes.contains(&"files_child_files".to_owned()),
        "{indexes:?}"
    );
    assert!(
        !indexes.contains(&"files_parent_visible_modified_name".to_owned()),
        "{indexes:?}"
    );

    let settled = indexer.rebuild().await.unwrap();
    assert_eq!(settled.database_mutations, 0);
    assert_eq!(settled.directory_snapshots_changed, 0);
}

#[tokio::test]
async fn known_tags_change_only_when_the_set_of_names_changes() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let first = content.path().join("a.txt");
    let second = content.path().join("b.txt");
    fs::write(&first, "x").unwrap();
    fs::write(&second, "y").unwrap();
    tag(&first, "Work,home");
    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();
    let mut known = writer.known_tags();
    assert_eq!(names(&known.borrow_and_update()), ["home", "Work"]);

    // 同一个标签换个大小写写在另一个文件上：集合没变，不通知。
    tag(&second, "work");
    indexer.rebuild_paths(vec![second.clone()]).await.unwrap();
    assert!(!known.has_changed().unwrap());

    tag(&second, "travel");
    indexer.rebuild_paths(vec![second]).await.unwrap();
    assert!(known.has_changed().unwrap());
    assert_eq!(names(&known.borrow_and_update()), ["home", "travel", "Work"]);
}

/// 同名不同色是两个标签：已知标签各一份；按名字找哪种颜色都出，带颜色只出同色的。
#[tokio::test]
async fn the_same_name_in_two_colors_is_two_tags() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let red = content.path().join("red.txt");
    let plain = content.path().join("plain.txt");
    fs::write(&red, "x").unwrap();
    fs::write(&plain, "y").unwrap();
    tag(&red, "工作");
    color(&red, "工作\tred");
    tag(&plain, "工作");
    let writer = writer_in(&db_dir);
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    indexer.rebuild().await.unwrap();

    let known = writer.known_tags().borrow().to_vec();
    assert_eq!(
        known.iter().map(Tag::identity).collect::<Vec<_>>(),
        [
            ("工作".to_owned(), TagColor::Red),
            ("工作".to_owned(), TagColor::Gray)
        ]
    );
    assert_eq!(search(&db_dir, &tagged("", &["工作"])).len(), 2);
    let mut red_only = tagged("", &[]);
    red_only.filters.required_tags = vec![crate::model::TagFilter {
        name: "工作".to_owned(),
        color: Some(TagColor::Red),
    }];
    let hits = search(&db_dir, &red_only);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, red);
    assert_eq!(hits[0].tags[0].color, TagColor::Red);
}

/// schema 16 的索引里标签没有颜色：升级时带标签的行重读（不读正文）后有了颜色，再启动什么都不写。
#[tokio::test]
async fn tags_indexed_without_colors_are_read_again_once() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let file = content.path().join("contract.txt");
    fs::write(&file, "signed needle").unwrap();
    tag(&file, "合同");
    color(&file, "合同\tblue");
    {
        let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
        indexer.rebuild().await.unwrap();
        indexer.writer().shutdown().unwrap();
    }
    let database_path = db_dir.path().join("search.sqlite");
    Connection::open(&database_path)
        .unwrap()
        .execute_batch(
            "UPDATE files SET tags = '合同', tag_keys = char(31) || '合同' || char(31)
                WHERE tags <> '';
             PRAGMA user_version = 16;",
        )
        .unwrap();

    let writer = Arc::new(crate::writer::IndexWriter::spawn(
        SearchDatabase::open(&database_path).unwrap(),
    ));
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    let upgraded = indexer.rebuild().await.unwrap();

    assert_eq!(upgraded.content_reads, 0);
    let hits = search(&db_dir, &tagged("needle", &["合同"]));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].tags[0].color, TagColor::Blue);
    assert_eq!(indexer.rebuild().await.unwrap().database_mutations, 0);
}

/// schema 19 的 `tag_keys` 只记标签自己：升级后带标签的行重读一次，按上层找得到下层，不重读正文。
#[tokio::test]
async fn tags_indexed_before_levels_are_read_again_once() {
    let content = tempdir().unwrap();
    let db_dir = tempdir().unwrap();
    let file = content.path().join("invoice.txt");
    fs::write(&file, "paid needle").unwrap();
    tag(&file, "工作/发票");
    {
        let indexer = SearchIndexer::new(writer_in(&db_dir), config_for(content.path()));
        indexer.rebuild().await.unwrap();
        indexer.writer().shutdown().unwrap();
    }
    let database_path = db_dir.path().join("search.sqlite");
    Connection::open(&database_path)
        .unwrap()
        .execute_batch(
            "UPDATE files SET tag_keys = char(31) || '工作/发票' || char(30) || 'gray' || char(31)
                WHERE tags <> '';
             PRAGMA user_version = 19;",
        )
        .unwrap();

    let writer = Arc::new(crate::writer::IndexWriter::spawn(
        SearchDatabase::open(&database_path).unwrap(),
    ));
    let indexer = SearchIndexer::new(Arc::clone(&writer), config_for(content.path()));
    let upgraded = indexer.rebuild().await.unwrap();

    assert_eq!(upgraded.content_reads, 0);
    assert_eq!(search(&db_dir, &tagged("needle", &["工作"])).len(), 1);
    assert_eq!(indexer.rebuild().await.unwrap().database_mutations, 0);
}
