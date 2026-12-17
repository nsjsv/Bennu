use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use file_search::SearchIndexConfig;
use file_search_daemon::{ExtractionStatus, IndexWriter, SearchDatabase, SearchIndexer};

#[tokio::test]
async fn a_crashed_extractor_is_retried_only_after_size_or_mtime_changes() {
    let tools = tempfile::tempdir().unwrap();
    let extractor = tools.path().join("pdftotext");
    fs::write(&extractor, "#!/bin/sh\nkill -KILL $$\n").unwrap();
    fs::set_permissions(&extractor, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PATH", tools.path());

    let content = tempfile::tempdir().unwrap();
    let path = content.path().join("broken.pdf");
    fs::write(&path, b"%PDF-1.7\n").unwrap();
    let database = tools.path().join("search.sqlite");
    let open = || {
        let writer = IndexWriter::spawn(SearchDatabase::open(&database).unwrap());
        SearchIndexer::new(
            Arc::new(writer),
            SearchIndexConfig {
                roots: vec![content.path().to_owned()],
                ..SearchIndexConfig::default()
            },
        )
    };
    let first = open();
    assert_eq!(first.rebuild().await.unwrap().content_reads, 1);
    first.writer().shutdown().unwrap();
    let reader = SearchDatabase::open_read_only(&database).unwrap();
    assert!(matches!(reader.content_status(&path).unwrap(),
        Some(ExtractionStatus::ToolFailed { message, .. }) if message.contains("SIGKILL")
    ));

    let indexer = open();
    let refresh = || indexer.rebuild_paths(vec![path.clone()]);
    assert_eq!(indexer.rebuild().await.unwrap().content_reads, 0);
    assert_eq!(refresh().await.unwrap().content_reads, 0);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(refresh().await.unwrap().content_reads, 0);

    let file = fs::File::options().write(true).open(&path).unwrap();
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    file.set_modified(modified).unwrap();
    assert_eq!(refresh().await.unwrap().content_reads, 1);
    assert_eq!(indexer.rebuild().await.unwrap().content_reads, 0);

    fs::write(&extractor, "#!/bin/sh\nprintf recovered\n").unwrap();
    file.set_len(32).unwrap();
    file.set_modified(modified).unwrap();
    assert_eq!(indexer.rebuild().await.unwrap().content_reads, 1);
    assert_eq!(
        reader.content_status(&path).unwrap(),
        Some(ExtractionStatus::Indexed)
    );
}
