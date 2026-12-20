use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use super::*;
use file_operations::{CompletedPathMigration, CompletedPathMigrations};

fn entry(path: &str, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(PathBuf::from(path), kind, EntryMetadata::default(), false)
}

fn loaded(entries: Vec<DirectoryEntry>) -> ExpandedDirectory {
    ExpandedDirectory {
        entries: entries.into(),
        listing_source: None,
        status: ExpandedDirectoryStatus::Loaded,
        is_expanded: true,
        is_collapsing: false,
        animation_progress: 1.0,
        load_generation: 1,
        load_context: None,
        load_cancel: None,
        directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
            field: file_core::SortField::Name,
            direction: file_core::SortDirection::Ascending,
        },
    }
}

fn context() -> IconGridExpansionContext {
    IconGridExpansionContext {
        pane_id: BrowserPaneId(9),
        current_dir: PathBuf::from("/workspace"),
        session_id: IconGridExpansionSessionId::new(17),
    }
}

fn anchor(parent: &str, path: &str, index: usize) -> IconGridExpansionAnchor {
    IconGridExpansionAnchor {
        parent_directory: PathBuf::from(parent),
        path: PathBuf::from(path),
        index,
    }
}

fn state_with_root() -> IconGridExpansionState {
    IconGridExpansionState::new(
        context(),
        anchor("/workspace", "/workspace/root", 0),
        loaded(vec![
            entry("/workspace/root/alpha", FileKind::Directory),
            entry("/workspace/root/beta", FileKind::Directory),
        ]),
    )
}

#[test]
fn follow_plan_advances_only_through_loaded_direct_directories() {
    let target = PathBuf::from("/workspace/root/alpha/report.txt");
    let mut state = IconGridExpansionState::following_directory_chain(
        context(),
        anchor("/workspace", "/workspace/root", 0),
        loaded(vec![entry("/workspace/root/alpha", FileKind::Directory)]),
        vec![PathBuf::from("/workspace/root/alpha")],
        PathBuf::from("/workspace/root/alpha"),
        target.clone(),
    );

    let IconGridExpansionFollowAdvance::StartChild(next) = state.advance_follow_plan() else {
        panic!("loaded root must yield the next direct directory");
    };
    assert_eq!(next.path, Path::new("/workspace/root/alpha"));
    assert!(state.insert_directory(
        next,
        loaded(vec![entry(
            "/workspace/root/alpha/report.txt",
            FileKind::File,
        )]),
    ));
    assert_eq!(
        state.advance_follow_plan(),
        IconGridExpansionFollowAdvance::RestoreSelection(target)
    );
    assert!(!state.has_follow_plan());
}

#[test]
fn follow_plan_rejects_missing_or_non_directory_next_component() {
    let mut state = IconGridExpansionState::following_directory_chain(
        context(),
        anchor("/workspace", "/workspace/root", 0),
        loaded(vec![entry("/workspace/root/alpha", FileKind::File)]),
        vec![PathBuf::from("/workspace/root/alpha")],
        PathBuf::from("/workspace/root/alpha"),
        PathBuf::from("/workspace/root/alpha/report.txt"),
    );

    assert_eq!(
        state.advance_follow_plan(),
        IconGridExpansionFollowAdvance::Invalid
    );
    assert!(!state.has_follow_plan());
}

#[test]
fn interactive_selection_chain_uses_only_the_selected_branch() {
    let mut state = state_with_root();
    assert!(state.insert_directory(
        anchor("/workspace/root", "/workspace/root/alpha", 0),
        loaded(vec![entry(
            "/workspace/root/alpha/report.txt",
            FileKind::File,
        )]),
    ));

    assert_eq!(
        state.interactive_expansion_chain_for_selection(Path::new(
            "/workspace/root/alpha/report.txt"
        )),
        Some(vec![
            PathBuf::from("/workspace/root"),
            PathBuf::from("/workspace/root/alpha"),
        ])
    );
    assert_eq!(
        state.interactive_expansion_chain_for_selection(Path::new("/workspace/root/beta")),
        Some(vec![PathBuf::from("/workspace/root")])
    );
}

#[test]
fn manual_dismissal_cancels_follow_plan() {
    let mut state = IconGridExpansionState::following_directory_chain(
        context(),
        anchor("/workspace", "/workspace/root", 0),
        loaded(Vec::new()),
        Vec::new(),
        PathBuf::from("/workspace/root"),
        PathBuf::from("/workspace/root"),
    );

    state.begin_root_dismissal();

    assert!(!state.has_follow_plan());
}

#[test]
fn one_parent_rejects_multiple_direct_branches() {
    let mut state = state_with_root();
    assert!(state.insert_directory(
        anchor("/workspace/root", "/workspace/root/alpha", 0),
        loaded(vec![entry("/workspace/root/alpha/a.txt", FileKind::File)]),
    ));
    assert!(!state.insert_directory(
        anchor("/workspace/root", "/workspace/root/beta", 1),
        loaded(vec![entry("/workspace/root/beta/b.txt", FileKind::File)]),
    ));

    assert_eq!(state.directory_count(), 2);
    assert!(state.contains_tree_path(Path::new("/workspace/root/alpha/a.txt")));
    assert!(state.directory(Path::new("/workspace/root/beta")).is_none());
}

#[test]
fn context_identity_rejects_each_stale_dimension() {
    let state = state_with_root();
    assert!(state.matches_context(
        BrowserPaneId(9),
        Path::new("/workspace"),
        IconGridExpansionSessionId::new(17),
    ));
    assert!(!state.matches_context(
        BrowserPaneId(10),
        Path::new("/workspace"),
        IconGridExpansionSessionId::new(17),
    ));
    assert!(!state.matches_context(
        BrowserPaneId(9),
        Path::new("/other"),
        IconGridExpansionSessionId::new(17),
    ));
    assert!(!state.matches_context(
        BrowserPaneId(9),
        Path::new("/workspace"),
        IconGridExpansionSessionId::new(18),
    ));
}

#[test]
fn root_reload_reports_removed_root() {
    let mut state = state_with_root();
    assert_eq!(
        state.reconcile_child_anchors(Path::new("/workspace"), &[]),
        IconGridAnchorReconciliation::RootRemoved,
    );
}

#[test]
fn in_tree_path_migration_preserves_expansion_identity() {
    let mut state = state_with_root();
    let migrations = CompletedPathMigrations::from(vec![CompletedPathMigration::new(
        PathBuf::from("/workspace/root"),
        PathBuf::from("/workspace/renamed"),
    )]);

    assert_eq!(
        state.migrate_completed_paths(&migrations),
        IconGridExpansionMigration::Retained,
    );
    assert_eq!(state.root_path(), Path::new("/workspace/renamed"));
    assert!(state.directory(Path::new("/workspace/renamed")).is_some());
}

#[test]
fn successful_removal_prunes_affected_branch_and_preserves_root() {
    let mut state = state_with_root();
    assert!(state.insert_directory(
        anchor("/workspace/root", "/workspace/root/alpha", 0),
        loaded(vec![entry(
            "/workspace/root/alpha/report.txt",
            FileKind::File,
        )]),
    ));

    let reconciliation = state.reconcile_removed_paths(&[PathBuf::from("/workspace/root/alpha")]);

    let IconGridRemovedPathReconciliation::Retained { hidden_paths } = reconciliation else {
        panic!("nested removal must preserve the root tree");
    };
    assert!(hidden_paths.contains(&PathBuf::from("/workspace/root/alpha")));
    assert!(hidden_paths.contains(&PathBuf::from("/workspace/root/alpha/report.txt")));
    assert!(state
        .directory(Path::new("/workspace/root/alpha"))
        .is_none());
    assert!(state.directory(Path::new("/workspace/root")).is_some());
}

/// 条目移进、移出当前文件夹或在展开的文件夹之间挪：只拿掉离开的那一格子树，其余展开都留着；
/// 留下的格子不改路径（格子里的旧条目等那里的监听重读）。
#[test]
fn entries_moved_between_folders_keep_the_rest_expanded() {
    let mut state = state_with_root();
    assert!(state.insert_directory(
        anchor("/workspace/root", "/workspace/root/alpha", 0),
        loaded(vec![entry(
            "/workspace/root/alpha/report.txt",
            FileKind::File,
        )]),
    ));
    let migrations = CompletedPathMigrations::from(vec![
        CompletedPathMigration::new(
            PathBuf::from("/workspace/root/alpha/report.txt"),
            PathBuf::from("/elsewhere/report.txt"),
        ),
        CompletedPathMigration::new(
            PathBuf::from("/elsewhere/incoming.txt"),
            PathBuf::from("/workspace/root/incoming.txt"),
        ),
        CompletedPathMigration::new(
            PathBuf::from("/workspace/root/beta"),
            PathBuf::from("/workspace/root/alpha/beta"),
        ),
    ]);

    assert_eq!(
        state.migrate_completed_paths(&migrations),
        IconGridExpansionMigration::Retained,
    );
    assert_eq!(state.root_path(), Path::new("/workspace/root"));
    assert!(state.directory(Path::new("/workspace/root")).is_some());
    assert!(state
        .directory(Path::new("/workspace/root/alpha"))
        .is_some());
}

/// 展开的子文件夹本身被搬到别的文件夹下：只收它这一格，顶层展开留着。
#[test]
fn expanded_child_moved_to_another_folder_drops_only_its_branch() {
    let mut state = state_with_root();
    assert!(state.insert_directory(
        anchor("/workspace/root", "/workspace/root/alpha", 0),
        loaded(Vec::new()),
    ));
    let migrations = CompletedPathMigrations::from(vec![CompletedPathMigration::new(
        PathBuf::from("/workspace/root/alpha"),
        PathBuf::from("/workspace/other/alpha"),
    )]);

    assert_eq!(
        state.migrate_completed_paths(&migrations),
        IconGridExpansionMigration::Retained,
    );
    assert!(state
        .directory(Path::new("/workspace/root/alpha"))
        .is_none());
    assert!(state.directory(Path::new("/workspace/root")).is_some());
}

#[test]
fn cross_tree_path_migration_invalidates_expansion() {
    let mut state = state_with_root();
    let migrations = CompletedPathMigrations::from(vec![CompletedPathMigration::new(
        PathBuf::from("/workspace/root"),
        PathBuf::from("/archive/root"),
    )]);

    assert_eq!(
        state.migrate_completed_paths(&migrations),
        IconGridExpansionMigration::Invalidated,
    );
}

/// 按路径找交互展开目录里的条目：不在展开目录里的、所在目录正在收起（不可交互）的找不到。
#[test]
fn entries_are_found_in_interactive_directories_only() {
    let mut state = state_with_root();
    assert!(state.entry(Path::new("/workspace/root/alpha")).is_some());
    assert!(state.entry(Path::new("/workspace/root/gamma")).is_none());
    assert!(state.entry(Path::new("/workspace/other/alpha")).is_none());

    state
        .directory_mut(Path::new("/workspace/root"))
        .unwrap()
        .contents
        .is_collapsing = true;

    assert!(state.entry(Path::new("/workspace/root/alpha")).is_none());
}
