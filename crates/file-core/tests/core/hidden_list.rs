//! `.hidden` 里写着的名字：只在它自己那一层里当隐藏的；变了要重读。

use std::time::Duration;

use super::*;

/// 列 `directory`：列出来的名字（带着算不算隐藏），和读到了几个隐藏的。
async fn listed(directory: &Path, options: ScanOptions) -> (Vec<(String, bool)>, usize) {
    let cancellation = tokio_util::sync::CancellationToken::new();
    let discovery = discover_directory_with_progress(directory, options, cancellation, |_| {})
        .await
        .unwrap();
    let mut entries = (discovery.entries.iter())
        .map(|entry| {
            let name = entry.name().to_string_lossy().into_owned();
            (name, entry.is_hidden())
        })
        .collect::<Vec<_>>();
    entries.sort();
    (entries, discovery.hidden_entries)
}

fn named(names: &[(&str, bool)]) -> Vec<(String, bool)> {
    (names.iter())
        .map(|(name, is_hidden)| ((*name).to_owned(), *is_hidden))
        .collect()
}

#[tokio::test]
async fn listed_names_are_hidden_in_their_own_folder_only() {
    let home = tempdir().unwrap();
    for folder in ["Public", "Public2", "中文 目录", "Documents/Public"] {
        fs::create_dir_all(home.path().join(folder)).unwrap();
    }
    let documents = home.path().join("Documents");
    for file in ["note.txt", "draft.txt"] {
        fs::write(home.path().join(file), []).unwrap();
        fs::write(documents.join(file), []).unwrap();
    }
    fs::write(home.path().join(".hidden"), "Public\n中文 目录\nnote.txt\n").unwrap();
    fs::write(documents.join(".hidden"), "draft.txt").unwrap();
    let options = ScanOptions::default();

    let shown = [
        ("Documents", false),
        ("Public2", false),
        ("draft.txt", false),
    ];
    assert_eq!(
        listed(home.path(), options.clone()).await,
        (named(&shown), 4)
    );
    let shown = [("Public", false), ("note.txt", false)];
    assert_eq!(listed(&documents, options).await, (named(&shown), 2));

    let with_hidden = ScanOptions {
        include_hidden: true,
        ..ScanOptions::default()
    };
    let all = [
        (".hidden", true),
        ("Documents", false),
        ("Public", true),
        ("Public2", false),
        ("draft.txt", false),
        ("note.txt", true),
        ("中文 目录", true),
    ];
    assert_eq!(listed(home.path(), with_hidden).await, (named(&all), 4));

    let toward_a_listed_name = ScanOptions {
        revealed_path: Some(home.path().join("Public/inside")),
        ..ScanOptions::default()
    };
    let revealed = [
        ("Documents", false),
        ("Public", true),
        ("Public2", false),
        ("draft.txt", false),
    ];
    let (names, _) = listed(home.path(), toward_a_listed_name).await;
    assert_eq!(names, named(&revealed));
}

/// 没碰过的条目也可能要藏、要露出来：清单新建、改了、删了都要求整个重读，别的文件变了不用。
#[tokio::test]
async fn every_change_to_the_list_asks_for_a_rescan() {
    let folder = tempdir().unwrap();
    let list = folder.path().join(".hidden");
    let note = folder.path().join("note.txt");
    let mut watcher = watch_directory(folder.path(), Duration::from_millis(20)).await;
    let mut changes_after = async |change: &dyn Fn()| {
        change();
        let heard = tokio::time::timeout(Duration::from_secs(5), watcher.recv());
        heard.await.expect("变化要报").unwrap().changes
    };
    let is_rescan =
        |change: &ResolvedEntryChange| matches!(change, ResolvedEntryChange::RescanRequired);

    let created = changes_after(&|| fs::write(&list, "note.txt").unwrap()).await;
    assert!(created.iter().any(is_rescan), "{created:?}");

    let hidden_note = changes_after(&|| fs::write(&note, "1").unwrap()).await;
    let [ResolvedEntryChange::Added(entry)] = &hidden_note[..] else {
        panic!("{hidden_note:?}");
    };
    assert!(entry.is_hidden(), "报来的条目带着清单说的");

    let edited = changes_after(&|| fs::write(&list, "other").unwrap()).await;
    assert!(edited.iter().any(is_rescan), "{edited:?}");

    let removed = changes_after(&|| fs::remove_file(&list).unwrap()).await;
    assert!(removed.iter().any(is_rescan), "{removed:?}");
}
