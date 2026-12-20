use std::collections::HashSet;
use std::path::PathBuf;

use file_core::{DirectoryEntry, DirectoryScan, EntryMetadata, FileKind};
use bennu_ui_types::window;

use crate::app::FileBrowser;
use crate::config;
use crate::model::BrowserLocation;
use crate::model::{
    BrowserPaneId, BrowserViewMode, DirectoryExpansionLoadContext, ExpandedDirectory,
    ExpandedDirectoryLoadRequest, ExpandedDirectoryStatus,
};
use crate::shortcuts::{MoveStep, SelectionMove};

fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(
        path,
        kind,
        EntryMetadata {
            len: 0,
            modified: None,
            ..EntryMetadata::default()
        },
        false,
    )
}

fn browser_with_entries(paths: &[PathBuf]) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    browser.tab_mut().entries = paths
        .iter()
        .cloned()
        .map(|path| test_entry(path, FileKind::File))
        .collect::<Vec<_>>()
        .into();
    browser
}

fn loaded_directory(entries: Vec<DirectoryEntry>) -> ExpandedDirectory {
    ExpandedDirectory {
        entries: entries.into(),
        listing_source: None,
        status: ExpandedDirectoryStatus::Loaded,
        is_expanded: true,
        is_collapsing: false,
        animation_progress: 1.0,
        load_generation: 0,
        load_context: None,
        load_cancel: None,
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: file_core::SortField::Name,
            direction: file_core::SortDirection::Ascending,
        },
    }
}

#[test]
fn right_arrow_enters_loaded_child_column_and_remembers_return_target() {
    let parent = PathBuf::from("/workspace/project");
    let first_child = PathBuf::from("/workspace/project/a.txt");
    let return_child = PathBuf::from("/workspace/project/notes.txt");
    let mut browser = browser_with_entries(&[parent.clone()]);
    browser.tab_mut().entries = vec![test_entry(parent.clone(), FileKind::Directory)].into();
    browser.tab_mut().expanded_directories.insert(
        parent.clone(),
        loaded_directory(vec![
            test_entry(first_child.clone(), FileKind::File),
            test_entry(return_child.clone(), FileKind::File),
        ]),
    );
    browser.tab_mut().deepest_open_column_directory = Some(parent.clone());

    browser.select_path(return_child.clone());
    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Left)));

    assert_eq!(browser.tab().selected, Some(parent.clone()));
    assert_eq!(
        browser.tab().deepest_open_column_directory,
        Some(parent.clone())
    );

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Right)));

    assert_eq!(browser.tab().selected, Some(return_child));
    assert_ne!(browser.tab().selected, Some(first_child));
    assert_eq!(browser.tab().deepest_open_column_directory, Some(parent));
}

#[test]
fn vertical_arrows_open_directory_contents_without_entering_child_column() {
    let first_parent = PathBuf::from("/workspace/a");
    let second_parent = PathBuf::from("/workspace/b");
    let second_child = PathBuf::from("/workspace/b/child.txt");
    let mut browser = browser_with_entries(&[first_parent.clone(), second_parent.clone()]);
    browser.tab_mut().entries = vec![
        test_entry(first_parent.clone(), FileKind::Directory),
        test_entry(second_parent.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().expanded_directories.insert(
        second_parent.clone(),
        loaded_directory(vec![test_entry(second_child.clone(), FileKind::File)]),
    );
    browser.select_path(first_parent);

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Down)));

    assert_eq!(browser.tab().selected, Some(second_parent.clone()));
    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([second_parent.clone()])
    );
    assert_eq!(
        browser.tab().deepest_open_column_directory,
        Some(second_parent)
    );
    assert_ne!(browser.tab().selected, Some(second_child));
}

#[test]
fn right_arrow_focuses_first_child_after_directory_loads() {
    let parent = PathBuf::from("/workspace/project");
    let child = PathBuf::from("/workspace/project/first.txt");
    let mut browser = browser_with_entries(&[parent.clone()]);
    browser.tab_mut().entries = vec![test_entry(parent.clone(), FileKind::Directory)].into();
    browser.select_path(parent.clone());

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Right)));

    assert_eq!(browser.tab().selected, Some(parent.clone()));
    assert!(browser.pending_keyboard_column_focus.is_some());
    let load_generation = browser
        .tab()
        .expanded_directories
        .get(&parent)
        .map(|expanded| expanded.load_generation)
        .unwrap_or_default();

    drop(browser.accept_complete_expanded_directory_fixture(
        ExpandedDirectoryLoadRequest {
            context: DirectoryExpansionLoadContext::BrowserTree {
                pane_id: BrowserPaneId::PRIMARY,
            },
            path: parent.clone(),
            generation: load_generation,
        },
        Ok(DirectoryScan {
            path: parent.clone(),
            entries: vec![test_entry(child.clone(), FileKind::File)],
            skipped: Vec::new(),
        }),
    ));

    assert_eq!(browser.tab().selected, Some(child));
    assert!(browser.pending_keyboard_column_focus.is_none());
    assert_eq!(browser.tab().deepest_open_column_directory, Some(parent));
}

#[test]
fn list_vertical_arrows_move_across_expanded_directory_levels() {
    let parent = PathBuf::from("/workspace/project");
    let child = PathBuf::from("/workspace/project/main.rs");
    let sibling = PathBuf::from("/workspace/readme.txt");
    let mut browser = browser_with_entries(&[parent.clone(), sibling.clone()]);
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().entries = vec![
        test_entry(parent.clone(), FileKind::Directory),
        test_entry(sibling.clone(), FileKind::File),
    ]
    .into();
    browser.tab_mut().expanded_directories.insert(
        parent.clone(),
        loaded_directory(vec![test_entry(child.clone(), FileKind::File)]),
    );
    browser.select_path(parent.clone());

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Down)));
    assert_eq!(browser.tab().selected, Some(child.clone()));

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Down)));
    assert_eq!(browser.tab().selected, Some(sibling));

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Up)));
    assert_eq!(browser.tab().selected, Some(child));
}

#[test]
fn list_right_arrow_expands_then_focuses_first_child() {
    let parent = PathBuf::from("/workspace/project");
    let child = PathBuf::from("/workspace/project/main.rs");
    let mut browser = browser_with_entries(&[parent.clone()]);
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().entries = vec![test_entry(parent.clone(), FileKind::Directory)].into();
    browser.tab_mut().expanded_directories.insert(
        parent.clone(),
        ExpandedDirectory {
            entries: vec![test_entry(child.clone(), FileKind::File)].into(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loaded,
            is_expanded: false,
            is_collapsing: false,
            animation_progress: 0.0,
            load_generation: 0,
            load_context: None,
            load_cancel: None,
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        },
    );
    browser.select_path(parent.clone());

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Right)));

    assert_eq!(browser.tab().selected, Some(parent.clone()));
    assert!(browser
        .tab()
        .expanded_directories
        .get(&parent)
        .is_some_and(|expanded| expanded.is_expanded));

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Right)));

    assert_eq!(browser.tab().selected, Some(child));
}

#[test]
fn list_left_arrow_collapses_then_focuses_visible_parent() {
    let parent = PathBuf::from("/workspace/project");
    let child = PathBuf::from("/workspace/project/src");
    let grandchild = PathBuf::from("/workspace/project/src/main.rs");
    let mut browser = browser_with_entries(&[parent.clone()]);
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().entries = vec![test_entry(parent.clone(), FileKind::Directory)].into();
    browser.tab_mut().expanded_directories.insert(
        parent.clone(),
        loaded_directory(vec![test_entry(child.clone(), FileKind::Directory)]),
    );
    browser.tab_mut().expanded_directories.insert(
        child.clone(),
        loaded_directory(vec![test_entry(grandchild, FileKind::File)]),
    );
    browser.select_path(child.clone());

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Left)));

    assert_eq!(browser.tab().selected, Some(child.clone()));
    assert!(browser
        .tab()
        .expanded_directories
        .get(&child)
        .is_some_and(|expanded| expanded.is_expanded && expanded.is_collapsing));

    for _ in 0..8 {
        drop(browser.advance_list_directory_animations());
    }

    assert!(browser
        .tab()
        .expanded_directories
        .get(&child)
        .is_some_and(|expanded| !expanded.is_expanded && !expanded.is_collapsing));

    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Left)));

    assert_eq!(browser.tab().selected, Some(parent));
}

#[test]
fn column_select_all_uses_hovered_column_directory() {
    let project = PathBuf::from("/workspace/project");
    let sibling = PathBuf::from("/workspace/readme.txt");
    let first_child = PathBuf::from("/workspace/project/a.txt");
    let second_child = PathBuf::from("/workspace/project/b.txt");
    let mut browser = browser_with_entries(&[project.clone(), sibling.clone()]);
    browser.tab_mut().entries = vec![
        test_entry(project.clone(), FileKind::Directory),
        test_entry(sibling, FileKind::File),
    ]
    .into();
    browser.tab_mut().expanded_directories.insert(
        project.clone(),
        loaded_directory(vec![
            test_entry(first_child.clone(), FileKind::File),
            test_entry(second_child.clone(), FileKind::File),
        ]),
    );
    browser.tab_mut().deepest_open_column_directory = Some(project.clone());
    browser.cursor_paste_directory = Some(project.clone());

    drop(browser.select_all_in_file_selection_scope());

    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([first_child.clone(), second_child])
    );
    assert_eq!(browser.tab().selected, Some(first_child));
    assert_eq!(browser.tab().deepest_open_column_directory, Some(project));
}

#[test]
fn column_select_all_hovered_directory_entry_stays_in_entry_column() {
    let project = PathBuf::from("/workspace/project");
    let sibling = PathBuf::from("/workspace/readme.txt");
    let child = PathBuf::from("/workspace/project/main.rs");
    let mut browser = browser_with_entries(&[project.clone(), sibling.clone()]);
    browser.tab_mut().entries = vec![
        test_entry(project.clone(), FileKind::Directory),
        test_entry(sibling.clone(), FileKind::File),
    ]
    .into();
    browser.tab_mut().expanded_directories.insert(
        project.clone(),
        loaded_directory(vec![test_entry(child, FileKind::File)]),
    );
    browser.tab_mut().deepest_open_column_directory = Some(project.clone());
    browser.hovered_entry = Some(project.clone());
    browser.cursor_paste_directory = Some(project.clone());

    drop(browser.select_all_in_file_selection_scope());

    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([project, sibling])
    );
}

#[test]
fn focused_preview_window_blocks_file_select_all_fallback() {
    let first = PathBuf::from("/workspace/first.txt");
    let second = PathBuf::from("/workspace/second.txt");
    let mut browser = browser_with_entries(&[first, second]);
    let preview_window = window::Id::unique();
    browser.preview_engine.preview_window = Some(preview_window);
    browser.focused_window = preview_window;

    drop(browser.select_all_in_file_selection_scope());

    assert!(browser.tab().selected_paths.is_empty());
    assert!(browser.tab().selected.is_none());
}

#[test]
fn trash_select_all_ignores_hovered_entry_real_parent() {
    let first = PathBuf::from("/home/user/.local/share/Trash/files/first.txt");
    let second = PathBuf::from("/home/user/.local/share/Trash/files/second.txt");
    let mut browser = browser_with_entries(&[first.clone(), second.clone()]);
    browser.tab_mut().location = BrowserLocation::Trash;
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.hovered_entry = Some(first.clone());

    drop(browser.select_all_in_file_selection_scope());

    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([first.clone(), second])
    );
    assert_eq!(browser.tab().selected, Some(first));
}

