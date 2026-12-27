//! 一棵树的几种：压缩包、文件夹，和数据库的表。

use std::path::PathBuf;

use file_core::FileKind;

use crate::engine::test_support::test_engine;
use crate::engine::PreviewLoadSurface;
use crate::folder_preview::FolderPreviewMessage;
use crate::preview::{ArchiveSummary, PreviewContent, PreviewState, PreviewTreeEntry};
use crate::preview_message::PreviewMessage;

use super::Panel;

fn archive_entry(
    id: usize,
    name: &str,
    kind: FileKind,
    depth: usize,
    parent: Option<usize>,
) -> PreviewTreeEntry {
    PreviewTreeEntry {
        id,
        name: name.to_owned(),
        kind,
        depth,
        parent,
        is_expanded: true,
        len: Some(2048),
        modified: None,
    }
}

fn archive(docs_open: bool) -> PreviewState {
    let mut docs = archive_entry(0, "docs", FileKind::Directory, 0, None);
    docs.is_expanded = docs_open;
    PreviewState::Ready(PreviewContent::Archive {
        entries: vec![
            docs,
            archive_entry(1, "readme.md", FileKind::File, 1, Some(0)),
            archive_entry(2, "photo.png", FileKind::File, 0, None),
        ],
        summary: ArchiveSummary {
            files: 2,
            folders: 1,
            unpacked_bytes: 4096,
            archive_bytes: 1024,
        },
    })
}

#[test]
fn an_archive_shows_its_tree_and_the_arrow_folds_a_folder() {
    let mut panel = Panel::showing(archive(true));
    for name in ["docs", "readme.md", "photo.png"] {
        assert!(panel.find(name).is_some(), "列出了 {name}");
    }
    assert!(
        panel
            .find("2 files · 1 folders · 4.0 KiB unpacked · packed to 25%")
            .is_some(),
        "底下一行总计"
    );
    let (docs_left, docs_y) = panel.left_of("docs").expect("docs");
    let (readme_left, readme_y) = panel.left_of("readme.md").expect("readme");
    assert!(
        readme_y > docs_y && readme_left > docs_left,
        "子项在下面、往里缩一层"
    );
    // 箭头在图标前面：名字左边让过间隔、图标，再往左半个箭头。
    panel.click((docs_left - 6.0 - 16.0 - 9.0, docs_y));
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::PreviewTreeDirectoryToggled(0)]
    ));

    let mut panel = Panel::showing(archive(false));
    assert!(panel.find("docs").is_some());
    assert!(panel.find("readme.md").is_none(), "收着的文件夹不列里面的");
    assert!(panel.find("photo.png").is_some());
}

#[test]
fn a_database_lists_its_tables_shows_the_first_one_and_a_click_picks_another() {
    use sandboxed_decoding::protocol::{SqliteCell, SqliteRows};

    use crate::sqlite_preview::{QueriedRows, SqliteDatabasePreview, SqliteTableSummary};
    let database = SqliteDatabasePreview {
        tables: vec![
            SqliteTableSummary {
                name: "songs".to_owned(),
                row_count: Some(2),
            },
            SqliteTableSummary {
                name: "artists".to_owned(),
                row_count: Some(7),
            },
        ],
    };
    let path = PathBuf::from("/data/library.db");
    let mut engine = test_engine(PreviewLoadSurface::MainWindow);
    drop(engine.start_sqlite_preview(path.clone(), &database));
    let state = engine.sqlite_preview.as_mut().expect("刚建好");
    state.table_rows = Some(Ok(QueriedRows::from(SqliteRows {
        columns: vec!["title".to_owned(), "plays".to_owned()],
        rows: vec![
            vec![
                SqliteCell::Text("Morning".to_owned()),
                SqliteCell::Integer(12),
            ],
            vec![SqliteCell::Text("Night".to_owned()), SqliteCell::Null],
        ],
        truncated: false,
    })));
    engine.preview = Some(PreviewState::Ready(PreviewContent::Sqlite(database)));
    engine.preview_shown_path = Some(path);
    let mut panel = Panel::with_engine(engine, None);
    for words in ["songs", "artists", "7", "title", "Morning", "12", "NULL"] {
        assert!(panel.find(words).is_some(), "有 {words}");
    }
    let (title_x, _) = panel.find("title").expect("列头");
    let (songs_x, _) = panel.find("songs").expect("表名");
    assert!(title_x > songs_x, "数据在表列表右边");
    let artists = panel.find("artists").expect("第二个表");
    panel.click(artists);
    assert!(matches!(
        &panel.runtime.app().sent[..],
        [PreviewMessage::SqlitePreview(
            crate::sqlite_preview::SqlitePreviewMessage::TableSelected(name)
        )] if name == "artists"
    ));
}

#[test]
fn a_table_that_cannot_be_read_says_why_and_a_late_answer_about_another_is_dropped() {
    use crate::sqlite_preview::{SqliteDatabasePreview, SqlitePreviewMessage, SqliteTableSummary};
    let table = |name: &str| SqliteTableSummary {
        name: name.to_owned(),
        row_count: Some(1),
    };
    let database = SqliteDatabasePreview {
        tables: vec![table("broken"), table("songs")],
    };
    let path = PathBuf::from("/data/library.db");
    let mut engine = test_engine(PreviewLoadSurface::MainWindow);
    engine.preview = Some(PreviewState::Ready(PreviewContent::Sqlite(
        database.clone(),
    )));
    engine.preview_shown_path = Some(path.clone());
    drop(engine.start_sqlite_preview(path, &database));
    let failed = |table: &str| SqlitePreviewMessage::TableRowsLoaded {
        generation: 1,
        table: table.to_owned(),
        rows: Err(format!("no such module: {table}")),
    };
    drop(engine.handle_sqlite_preview_message(SqlitePreviewMessage::TableSelected("songs".into())));
    drop(engine.handle_sqlite_preview_message(failed("broken")));
    let state = engine.sqlite_preview.as_ref().expect("开着");
    assert!(state.table_rows.is_none(), "还在等点的那个表");

    drop(engine.handle_sqlite_preview_message(failed("songs")));
    let mut panel = Panel::with_engine(engine, None);
    assert!(panel.find("no such module: songs").is_some());
}

#[test]
fn a_folder_shows_its_tree_and_a_row_can_be_selected_and_opened() {
    let root = PathBuf::from("/data/shown");
    let entry = |name: &str, kind, len| {
        let metadata = file_core::EntryMetadata {
            len,
            ..Default::default()
        };
        file_core::DirectoryEntry::new(root.join(name), kind, metadata, false)
    };
    let listing = vec![
        entry("docs", FileKind::Directory, 0),
        entry("photo.png", FileKind::File, 2048),
    ];
    let mut folder =
        crate::folder_preview::FolderPreview::new(root.clone(), listing, Default::default());
    drop(folder.begin(1, 1));
    let mut panel = Panel::showing(PreviewState::Ready(PreviewContent::Folder(Box::new(
        folder,
    ))));

    for words in ["docs", "Reading…", "photo.png", "2.0 KiB"] {
        assert!(panel.find(words).is_some(), "列出了 {words}");
    }
    assert!(
        panel
            .find("Calculating… 1 files · 1 folders · 2.0 KiB in total")
            .is_some(),
        "底下一行总计"
    );

    let photo = panel.find("photo.png").expect("photo");
    panel.click(photo);
    panel.click(photo);
    assert!(panel.runtime.app().sent.iter().any(|sent| matches!(
        sent,
        PreviewMessage::FolderPreview(FolderPreviewMessage::Selected(path))
            if *path == root.join("photo.png")
    )));
    assert!(panel.runtime.app().sent.iter().any(|sent| matches!(
        sent,
        PreviewMessage::FolderEntryOpened { path, kind: FileKind::File }
            if *path == root.join("photo.png")
    )));
}
