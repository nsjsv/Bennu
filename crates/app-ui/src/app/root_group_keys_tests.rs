//! 读目录时分组键跟着一批批追加：每批之后都对得上当时的列表，和从头整份算的分法一样，读的过程中
//! 一直按组显示，也不用交给后台（后台拿着列表时下一批追加只能整份复制）。

use std::path::PathBuf;

use file_core::{
    DirectoryDiscoveryBatch, DirectoryEntry, DiscoveredDirectoryEntry, EntryMetadata, FileKind,
    SortDirection,
};

use super::FileBrowser;
use crate::config;
use crate::model::{
    BrowserLocation, BrowserViewMode, DirectoryCollectionPhase, DirectoryEntrySnapshot,
    DirectoryLoadRequest, FileGroupingMode,
};
use crate::root_groups::RootGroupKeys;
use crate::transfer_placeholders::PlaceholderPlacement;

fn file_entry(name: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from("/workspace").join(name),
        FileKind::File,
        EntryMetadata::default(),
        false,
        false,
        false,
    )
}

/// 分好的样子：（组头, 这组依次是哪几个下标）。
fn sections(keys: &RootGroupKeys) -> Vec<(Option<String>, Vec<u32>)> {
    let grouped = keys.partition(
        &PlaceholderPlacement::default(),
        SortDirection::Ascending,
        bennu_localization::UiLanguage::English,
    );
    grouped
        .sections
        .iter()
        .map(|section| {
            (
                section
                    .descriptor
                    .as_ref()
                    .map(|descriptor| descriptor.title.clone()),
                grouped.order[section.members.clone()].to_vec(),
            )
        })
        .collect()
}

#[test]
fn group_keys_follow_discovery_batches() {
    let mut user_config = config::default_user_config();
    user_config.file_grouping = FileGroupingMode::Kind;
    let (mut browser, _) = FileBrowser::new(user_config);
    let directory = PathBuf::from("/workspace");
    browser.tab_mut().location = BrowserLocation::Directory(directory.clone());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Discovering;
    browser.tab_mut().entries = DirectoryEntrySnapshot::default();
    let pane_id = browser.active_pane_id();
    let request = DirectoryLoadRequest {
        pane_id,
        path: directory.clone(),
        generation: browser.pane().directory_load_generation,
    };

    for batch in [
        &["b.png", "a.txt", "z.zip"][..],
        &["c.png", "d.mp4", "e.txt"],
    ] {
        let entries = batch
            .iter()
            .map(|name| DiscoveredDirectoryEntry::from(&file_entry(name)))
            .collect();
        drop(browser.accept_directory_discovery_batch(
            request.clone(),
            DirectoryDiscoveryBatch {
                path: directory.clone(),
                entries,
                warnings: Vec::new(),
            },
        ));

        let tab = browser.tab();
        let followed = tab
            .root_groups
            .keys_for(&tab.entries)
            .expect("每来一批，键都对得上这时的列表");
        let recomputed = browser
            .root_groups_request(pane_id)
            .unwrap()
            .compute(&tab.entries);
        assert_eq!(sections(&followed), sections(&recomputed), "{batch:?}");
    }
}
