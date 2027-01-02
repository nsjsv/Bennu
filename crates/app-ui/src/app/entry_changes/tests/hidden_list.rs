//! 写在 `.hidden` 里的名字：程序自己改名时不读盘、不知道，监视器报来才知道要藏。

use file_core::HiddenNames;

use super::*;

/// 在程序里把 `a.txt` 改成写在 `.hidden` 里的名字：先照新名字列着，监视器说它该藏起来就拿掉，不留到下次重读。
#[tokio::test]
async fn an_entry_renamed_to_a_listed_name_leaves_once_the_watcher_says_so() {
    let workspace = tempfile::tempdir().unwrap();
    let [before, after] = ["a.txt", "listed.txt"].map(|name| workspace.path().join(name));
    std::fs::write(&before, b"a").unwrap();
    std::fs::write(workspace.path().join("b.txt"), b"b").unwrap();
    std::fs::write(workspace.path().join(".hidden"), "listed.txt").unwrap();
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(workspace.path().to_path_buf());
    let listing =
        crate::model::PrebuiltDirectoryDiscovery::build(discovery_for(workspace.path()).await);
    browser.tab_mut().listing_source = Some(listing.source);
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
    browser.set_entries(listing.display_entries);

    std::fs::rename(&before, &after).unwrap();
    let existing = browser.find_discovered_entry(&before).unwrap();
    let renamed = ResolvedEntryChange::Renamed {
        from: before,
        to: existing.renamed_to(after.clone(), "listed.txt".into()),
    };
    drop(browser.apply_entry_changes(workspace.path(), &[renamed]));
    assert_eq!(entry_paths(&browser), ["b.txt", "listed.txt"]);

    let hidden_names = HiddenNames::of(workspace.path());
    let seen = DiscoveredDirectoryEntry::read(&after, &hidden_names).unwrap();
    let reported = ResolvedEntryChange::Added(seen);
    assert!(
        reported.affects_listing(&browser.options),
        "不能在监听那头就丢掉"
    );
    drop(browser.apply_entry_changes(workspace.path(), &[reported]));

    assert_eq!(entry_paths(&browser), ["b.txt"]);
}
