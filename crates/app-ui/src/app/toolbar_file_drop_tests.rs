//! 拖到工具栏按钮上的文件：哪些按钮接、查路径、按命令交给已有的入口。

use std::path::{Path, PathBuf};

use super::*;
use crate::actions::type_filter::{TypeFilter, TypePattern};
use crate::actions::{ActionDefinition, ActionLibrary, ActionNotice, ActionStep};
use crate::app::actions::ActionMessage;
use crate::app::task_driving_tests::plan_now;
use crate::config;
use crate::model::{BrowserLocation, SplitAxis};

fn browser_in(directory: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(directory.to_path_buf());
    browser.system_focused_window = Some(bennu_ui_types::window::Id::unique());
    browser
}

fn builtin(action: ShortcutAction) -> ShortcutTarget {
    ShortcutTarget::Builtin(action)
}

fn action(stem: &str, types: TypeFilter) -> ActionDefinition {
    ActionDefinition {
        id: ActionId::from_file_stem(stem),
        name: stem.to_owned(),
        file: PathBuf::from(format!("/actions/{stem}.toml")),
        types,
        steps: vec![ActionStep::CopyPaths],
        notice: ActionNotice::Silent,
        watch: None,
    }
}

#[test]
fn only_buttons_that_act_on_files_take_dropped_files() {
    let directory = tempfile::tempdir().unwrap();
    let mut browser = browser_in(directory.path());
    for takes in [
        builtin(ShortcutAction::Delete),
        builtin(ShortcutAction::DeletePermanently),
        builtin(ShortcutAction::CopyPath),
        builtin(ShortcutAction::FileProperties),
        builtin(ShortcutAction::EditTags),
        builtin(ShortcutAction::OpenSelected),
        builtin(ShortcutAction::AddToFavorites),
        builtin(ShortcutAction::OpenExternalTerminal),
        ShortcutTarget::Action(ActionId::from_file_stem("anything")),
    ] {
        assert!(browser.toolbar_button_takes_files(&takes), "{takes:?}");
    }
    for ignores in [
        builtin(ShortcutAction::ColumnsView),
        builtin(ShortcutAction::NavigateBack),
        builtin(ShortcutAction::ToggleRightDock),
        builtin(ShortcutAction::Copy),
    ] {
        assert!(!browser.toolbar_button_takes_files(&ignores), "{ignores:?}");
    }

    // 复制 / 移动到另一侧要有另一侧。
    let copy_across = builtin(ShortcutAction::CopyToOtherPane);
    assert!(!browser.toolbar_button_takes_files(&copy_across));
    drop(browser.open_directory_in_split(directory.path().to_path_buf(), SplitAxis::Horizontal));
    assert!(browser.toolbar_button_takes_files(&copy_across));
    assert!(browser.toolbar_button_takes_files(&builtin(ShortcutAction::MoveToOtherPane)));
}

#[tokio::test]
async fn dropped_paths_that_are_not_real_files_are_left_out() {
    let directory = tempfile::tempdir().unwrap();
    let report = directory.path().join("report.txt");
    let folder = directory.path().join("photos");
    let bundle = directory.path().join("bundle.zip");
    std::fs::write(&report, b"data").unwrap();
    std::fs::write(&bundle, b"zip").unwrap();
    std::fs::create_dir(&folder).unwrap();

    let items = inspect_dropped_paths(vec![
        report.clone(),
        bundle.join("inside.txt"),
        folder.clone(),
        directory.path().join("gone.txt"),
    ])
    .await;

    assert_eq!(items, vec![(report, false), (folder, true)]);
}

#[test]
fn a_dropped_action_runs_on_the_dropped_items_or_says_it_does_not_apply() {
    let directory = tempfile::tempdir().unwrap();
    let videos_only = TypeFilter::Patterns(vec![TypePattern::parse(
        "video/*",
        &file_core::mime::MimeDatabase::system(),
    )
    .unwrap()]);
    let mut browser = browser_in(directory.path());
    drop(browser.handle_action_message(ActionMessage::LibraryLoaded(
        ActionLibrary::from_definitions(vec![
            action("for-videos", videos_only),
            action("anything", TypeFilter::Anything),
        ]),
    )));
    let notes = vec![(directory.path().join("notes.txt"), false)];

    drop(browser.run_dropped_files_command(
        DroppedFilesCommand::Action(ActionId::from_file_stem("for-videos")),
        notes.clone(),
    ));
    assert_eq!(browser.action_runs.runs_started(), 0);
    let hint = browser
        .action_hint
        .as_ref()
        .expect("a hint in the status bar");
    assert!(hint.text.contains("for-videos"), "{}", hint.text);

    drop(browser.run_dropped_files_command(
        DroppedFilesCommand::Action(ActionId::from_file_stem("anything")),
        notes,
    ));
    assert_eq!(browser.action_runs.runs_started(), 1);
}

#[test]
fn dropped_files_go_where_the_button_would_send_the_selection() {
    let directory = tempfile::tempdir().unwrap();
    let report = directory.path().join("report.txt");
    let folder = directory.path().join("photos");
    let items = vec![(report.clone(), false), (folder.clone(), true)];
    let mut browser = browser_in(directory.path());

    drop(browser.run_dropped_files_command(DroppedFilesCommand::DeletePermanently, items.clone()));
    assert!(
        matches!(
            &browser.destructive_action_confirmation,
            Some(DestructiveActionConfirmation::DeletePermanently { paths })
                if *paths == [report.clone(), folder.clone()]
        ),
        "deleting for good still asks first"
    );
    browser.destructive_action_confirmation = None;

    let trashing = browser.run_dropped_files_command(DroppedFilesCommand::Trash, items.clone());
    plan_now(&mut browser, trashing);
    assert_eq!(browser.operation_queue.tasks().len(), 1);

    drop(browser.run_dropped_files_command(DroppedFilesCommand::EditTags, items.clone()));
    assert_eq!(
        browser
            .tag_editor
            .as_ref()
            .map(|editor| editor.targets.clone()),
        Some([report.clone(), folder.clone()].into())
    );

    // 收藏只收文件夹。
    drop(browser.run_dropped_files_command(DroppedFilesCommand::AddToFavorites, items));
    let favorites: Vec<PathBuf> = browser
        .sidebar_favorite_locations()
        .into_iter()
        .map(|location| location.path)
        .collect();
    assert!(favorites.contains(&folder));
    assert!(!favorites.contains(&report));

    // 只拖了一个文件夹，「打开」就进去。
    drop(
        browser.run_dropped_files_command(DroppedFilesCommand::Open, vec![(folder.clone(), true)]),
    );
    assert_eq!(browser.tab().location, BrowserLocation::Directory(folder));
}

fn planned(openings: &desktop_linux::DefaultOpenings) -> Message {
    Message::Toolbar(ToolbarMessage::DroppedFilesPlanned(Ok(openings.clone())))
}

#[test]
fn dropped_files_without_a_default_program_go_to_open_with() {
    let directory = tempfile::tempdir().unwrap();
    let mut browser = browser_in(directory.path());
    let openings = desktop_linux::DefaultOpenings {
        by_application: Vec::new(),
        without_default: vec![PathBuf::from("/d/a.bin"), PathBuf::from("/d/b.bin")],
    };
    drop(browser.update(planned(&openings)));
    assert!(browser.open_with.is_some());
}
