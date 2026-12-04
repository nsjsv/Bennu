use std::path::{Path, PathBuf};

use file_core::DirectoryDiscovery;
use file_core::{discover_directory_with_progress, DirectoryMetadataRequirement, ScanOptions};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::model::{BrowserLocation, DirectoryOrderPhase};

async fn discover(path: &Path) -> DirectoryDiscovery {
    discover_directory_with_progress(
        path,
        ScanOptions::default(),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap()
}

/// 多栏：根目录里展开着 `expanded`（5 个文件），选中其中的 child-3.dat。返回临时目录、窗格、
/// 展开目录、选中项在它扫描结果里的下标。
async fn browser_with_selected_expanded_child() -> (tempfile::TempDir, FileBrowser, PathBuf, usize)
{
    let root = tempfile::tempdir().unwrap();
    let expanded_path = root.path().join("expanded");
    std::fs::create_dir(&expanded_path).unwrap();
    for index in 0..5 {
        std::fs::write(expanded_path.join(format!("child-{index}.dat")), [0_u8; 8]).unwrap();
    }
    let root_discovery = discover(root.path()).await;
    let expanded_discovery = discover(&expanded_path).await;
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().location = BrowserLocation::Directory(root.path().to_path_buf());
    let request = browser.next_directory_load_request(root.path().to_path_buf());
    drop(browser.accept_directory_discovery(
        request,
        crate::model::PrebuiltDirectoryDiscovery::build(root_discovery),
    ));
    browser.tab_mut().expanded_directories.insert(
        expanded_path.clone(),
        ExpandedDirectory {
            entries: crate::model::PrebuiltDirectoryDiscovery::build(expanded_discovery.clone())
                .display_entries,
            listing_source: Some(
                crate::model::PrebuiltDirectoryDiscovery::build(expanded_discovery).source,
            ),
            status: ExpandedDirectoryStatus::Loaded,
            is_expanded: true,
            is_collapsing: false,
            animation_progress: 1.0,
            load_generation: 3,
            load_context: None,
            load_cancel: None,
            directory_order_phase: DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        },
    );
    let selected = expanded_path.join("child-3.dat");
    let selected_index = browser.tab().expanded_directories[&expanded_path]
        .entries
        .find(&selected)
        .and_then(|entry| entry.discovery_index())
        .expect("the selected child has a discovery index");
    browser.tab_mut().selected_paths.insert(selected);
    (root, browser, expanded_path, selected_index)
}

/// 选中的条目在展开的子目录里：按那个目录自己的扫描结果补元数据，只补选中的那一个。
#[tokio::test]
async fn a_selected_entry_in_an_expanded_directory_demands_only_its_metadata() {
    let (_root, mut browser, expanded_path, selected_index) =
        browser_with_selected_expanded_child().await;
    browser.directory_metadata_in_flight.clear();

    drop(browser.schedule_selected_metadata_for_all_panes());

    let demanded: Vec<_> = browser
        .directory_metadata_in_flight
        .iter()
        .map(|key| (key.context, key.requirement, key.index))
        .collect();
    assert_eq!(demanded.len(), 1, "{demanded:?}");
    let (context, requirement, index) = demanded[0];
    assert!(matches!(
        context,
        DirectoryMetadataLoadContext::Expanded { path, load_generation: 3, .. } if path == &expanded_path
    ));
    assert_eq!(requirement, DirectoryMetadataRequirement::Filesystem);
    assert_eq!(index, selected_index);
}

fn demanded_indices(browser: &FileBrowser) -> Vec<usize> {
    browser
        .directory_metadata_in_flight
        .iter()
        .map(|key| key.index)
        .collect()
}

/// 那次请求结束了、条目却还在等（这里不真去补）：`finish` 之后在飞的表空了。
fn finish_without_resolving(browser: &mut FileBrowser, expanded_path: &Path, index: usize) {
    let context = DirectoryMetadataLoadContext::Expanded {
        pane_id: BrowserPaneId::PRIMARY,
        path: expanded_path.to_path_buf(),
        load_generation: 3,
    };
    browser
        .directory_metadata_in_flight
        .finish(&crate::model::DirectoryMetadataLoadRequest {
            context,
            request_generation: 0,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: vec![index],
        });
}

/// 悬停、滚动每次都会走到选中项的需求：选中和条目都没变时不再把选中项找一遍（全选 10 万项时
/// 每次悬停都要几毫秒）。
#[tokio::test]
async fn an_unchanged_selection_is_not_looked_up_again() {
    let (_root, mut browser, expanded_path, selected_index) =
        browser_with_selected_expanded_child().await;
    browser.directory_metadata_in_flight.clear();
    drop(browser.schedule_selected_metadata_for_all_panes());
    assert_eq!(demanded_indices(&browser), [selected_index]);
    finish_without_resolving(&mut browser, &expanded_path, selected_index);

    drop(browser.schedule_selected_metadata_for_all_panes());
    assert!(demanded_indices(&browser).is_empty());

    // 选中多了一项：只找新加的那一项（条目没变，原来那项上次已经发过）。
    let other = expanded_path.join("child-1.dat");
    browser.tab_mut().selected_paths.insert(other);
    drop(browser.schedule_selected_metadata_for_all_panes());
    assert_eq!(demanded_indices(&browser).len(), 1);
}

/// 请求被取消（或读失败）时条目还在等：下一次触发要重新发出，不能因为选中没变就再也不补。
#[tokio::test]
async fn a_cancelled_request_is_demanded_again_on_the_next_trigger() {
    let (_root, mut browser, expanded_path, selected_index) =
        browser_with_selected_expanded_child().await;
    browser.directory_metadata_in_flight.clear();
    drop(browser.schedule_selected_metadata_for_all_panes());
    let context = DirectoryMetadataLoadContext::Expanded {
        pane_id: BrowserPaneId::PRIMARY,
        path: expanded_path.clone(),
        load_generation: 3,
    };
    drop(browser.accept_directory_metadata_resolution(
        crate::model::DirectoryMetadataLoadRequest {
            context,
            request_generation: 0,
            requirement: DirectoryMetadataRequirement::Filesystem,
            targets: vec![selected_index],
        },
        Err(crate::model::DirectoryMetadataLoadFailure::Cancelled),
    ));
    assert!(demanded_indices(&browser).is_empty());

    drop(browser.schedule_selected_metadata_for_all_panes());
    assert_eq!(demanded_indices(&browser), [selected_index]);
}
