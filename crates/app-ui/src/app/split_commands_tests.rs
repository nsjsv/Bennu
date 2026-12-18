use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use iced::event;
use iced::keyboard::{key, Key, Modifiers};

use super::FileBrowser;
use crate::config;
use crate::model::{BrowserLocation, BrowserPaneLayout, BrowserViewMode};
use crate::shortcuts::{FileContentKey, ShortcutAction};

fn browser_in(directory: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(directory.to_path_buf());
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    browser
}

fn press(browser: &mut FileBrowser, key: Key, modifiers: Modifiers) {
    drop(browser.handle_keyboard_key_pressed(key.clone(), key, modifiers, event::Status::Ignored));
}

fn f(number: u8) -> Key {
    Key::Named(match number {
        3 => key::Named::F3,
        _ => unreachable!("only F3 is pressed directly here"),
    })
}

fn tab_count(browser: &FileBrowser) -> usize {
    browser.panes.iter().map(|pane| pane.tabs.len()).sum()
}

#[test]
fn f3_splits_the_current_folder_and_merges_back_without_losing_tabs() {
    let mut browser = browser_in(Path::new("/workspace"));
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);

    press(&mut browser, f(3), Modifiers::default());
    assert!(matches!(
        browser.pane_layout,
        BrowserPaneLayout::Split { .. }
    ));
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Directory(PathBuf::from("/workspace"))
    );
    assert_eq!(browser.tab().chosen_view_mode(), BrowserViewMode::List);
    let right_side = browser.active_pane_id();

    // 右边再开一个标签页，再切回左边合并：右边的两个标签页都并过来，当前标签页不变。
    press(&mut browser, Key::Character("t".into()), Modifiers::CTRL);
    press(&mut browser, f(3), Modifiers::CTRL);
    assert_ne!(browser.active_pane_id(), right_side);
    let left_tab = browser.pane().active_tab_id;

    press(&mut browser, f(3), Modifiers::default());
    assert!(matches!(
        browser.pane_layout,
        BrowserPaneLayout::Single { .. }
    ));
    assert_eq!(browser.panes.len(), 1);
    assert_eq!(tab_count(&browser), 3);
    assert_eq!(browser.pane().active_tab_id, left_tab);
}

/// 跑完按键返回的任务，取出冲突检查带回来的传输（目标路径和是移动还是复制）。
async fn checked_transfers(
    task: crate::task::Task<crate::model::Message>,
) -> Option<(crate::model::TransferConflictMode, Vec<PathBuf>)> {
    use iced::futures::StreamExt;

    let mut stream = crate::task::into_iced_stream(task)?;
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(crate::model::Message::TransferConflictsChecked {
            mode,
            transfers,
            ..
        }) = action
        {
            return Some((
                mode,
                transfers
                    .into_iter()
                    .map(|transfer| transfer.target)
                    .collect(),
            ));
        }
    }
    None
}

#[tokio::test]
async fn shift_f5_and_shift_f6_copy_and_move_into_the_other_side() {
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let report = left.path().join("report.txt");
    std::fs::write(&report, b"data").unwrap();
    let mut browser = browser_in(left.path());
    browser.tab_mut().entries = vec![DirectoryEntry::new(
        report.clone(),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )]
    .into();
    browser.select_path(report.clone());
    let copy = FileContentKey::Action(ShortcutAction::CopyToOtherPane);
    let move_key = FileContentKey::Action(ShortcutAction::MoveToOtherPane);

    // 没分屏时不做事。
    assert_eq!(
        checked_transfers(browser.invoke_routed_file_content_key(copy.clone())).await,
        None
    );

    drop(browser.open_directory_in_split(
        right.path().to_path_buf(),
        crate::model::SplitAxis::Horizontal,
    ));
    press(&mut browser, f(3), Modifiers::CTRL);
    browser.select_path(report.clone());
    // 之前剪切的东西不受“移动到另一侧”影响。
    browser.clipboard_batch = Some(crate::model::ClipboardBatch::new(
        crate::model::PendingOperation::Move(crate::model::TransferSources {
            paths: vec![PathBuf::from("/elsewhere/cut.txt")],
            access: desktop_linux::FileAccess::Own,
        }),
    ));

    let expected = vec![right.path().join("report.txt")];
    assert_eq!(
        checked_transfers(browser.invoke_routed_file_content_key(copy.clone())).await,
        Some((crate::model::TransferConflictMode::Copy, expected.clone()))
    );
    assert_eq!(
        checked_transfers(browser.invoke_routed_file_content_key(move_key.clone())).await,
        Some((crate::model::TransferConflictMode::Move, expected))
    );
    assert!(browser.clipboard_batch.is_some());
}

/// 显不显示隐藏文件、怎么排序是两侧共用的规则：在哪一侧改，两侧都按新规则重读。
#[test]
fn listing_rule_changes_reload_both_sides_of_the_split() {
    let mut browser = browser_in(Path::new("/workspace"));
    drop(browser.open_directory_in_split(
        PathBuf::from("/elsewhere"),
        crate::model::SplitAxis::Horizontal,
    ));
    let generations = |browser: &FileBrowser| {
        browser
            .pane_layout
            .visible_pane_ids()
            .into_iter()
            .map(|pane_id| {
                browser
                    .pane_by_id(pane_id)
                    .unwrap()
                    .directory_load_generation
            })
            .collect::<Vec<_>>()
    };
    let all_reloaded = |before: &[u64], after: &[u64]| {
        before.len() == 2
            && before
                .iter()
                .zip(after)
                .all(|(before, after)| after > before)
    };

    let before = generations(&browser);
    drop(browser.toggle_show_hidden_files());
    let after_hidden = generations(&browser);
    assert!(all_reloaded(&before, &after_hidden));
    for pane_id in browser.pane_layout.visible_pane_ids() {
        assert!(browser.listing_options(pane_id).include_hidden);
    }

    let active = browser.active_pane_id();
    drop(browser.select_list_sort_column(active, crate::model::ListColumnKind::Size));
    assert!(all_reloaded(&after_hidden, &generations(&browser)));
}
