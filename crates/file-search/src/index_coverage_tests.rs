//! 「索引管不管这个目录」（`SearchIndexConfig::indexes_directory`）和爬虫进不进得去它必须是同一回事：
//! 说管却没建过，在那里搜就只剩空结果；说不管却建过，就白白当场遍历。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use crate::config::{SearchExcludeRules, SearchIndexConfig};
use crate::filesystem::{FilesystemObservation, LocalFilesystemBoundary};

#[test]
fn the_index_answers_exactly_the_directories_the_crawler_reaches() {
    let home = tempdir().unwrap();
    let home = home.path();
    for directory in [
        "Documents/work",
        ".local/share/app/sub/.cache/thumbnails",
        "project/.git/objects",
        "project/node_modules/package",
        "project/target/debug",
        "media/album",
        ".config/editor",
    ] {
        fs::create_dir_all(home.join(directory)).unwrap();
    }
    fs::write(home.join("media/.nomedia"), "").unwrap();
    let config = SearchIndexConfig {
        roots: vec![
            home.to_path_buf(),
            home.join(".local/share/app"),
            home.join(".config"),
        ],
        excluded_paths: Vec::new(),
        unavailable_roots: Vec::new(),
        ..SearchIndexConfig::default()
    };
    let rules = SearchExcludeRules::from_index_config(&config).unwrap();
    let directories = walkdir(home);

    let mut indexed = BTreeSet::new();
    for directory in &directories {
        let owning_root = config.owning_root(directory).unwrap();
        let crawler_reaches = matches!(
            LocalFilesystemBoundary::open(owning_root, &rules)
                .unwrap()
                .inspect_path(directory)
                .unwrap(),
            FilesystemObservation::Complete(_)
        );
        assert_eq!(
            config.indexes_directory(directory),
            crawler_reaches,
            "{directory:?}"
        );
        if crawler_reaches {
            indexed.insert(directory.strip_prefix(home).unwrap().to_path_buf());
        }
    }
    assert_eq!(
        indexed,
        [
            "",
            ".config",
            ".config/editor",
            ".local/share/app",
            ".local/share/app/sub",
            "Documents",
            "Documents/work",
            "project",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect()
    );
}

fn walkdir(directory: &Path) -> Vec<PathBuf> {
    let mut directories = vec![directory.to_path_buf()];
    for entry in fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            directories.extend(walkdir(&entry.path()));
        }
    }
    directories
}
