//! 拖到工具栏按钮上的文件：哪些按钮接、查路径、按命令交给已有的入口。

use std::path::{Path, PathBuf};

use super::*;
use crate::actions::type_filter::{TypeFilter, TypePattern};
use crate::actions::{ActionDefinition, ActionLibrary, ActionNotice, ActionStep};
use crate::app::actions::ActionMessage;
use crate::config;
use crate::model::{BrowserLocation, SplitAxis};

fn browser_in(directory: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(directory.to_path_buf());
    browser.system_focused_window = Some(iced::window::Id::unique());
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

    drop(browser.run_dropped_files_command(DroppedFilesCommand::Trash, items.clone()));
    assert_eq!(browser.operation_queue.tasks().len(), 1);

    drop(browser.run_dropped_files_command(DroppedFilesCommand::EditTags, items.clone()));
    assert_eq!(
        browser
            .tag_editor
            .as_ref()
            .map(|editor| editor.targets.clone()),
        Some(vec![report.clone(), folder.clone()])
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

/// 能接文件的项挂落点；收进「»」的、编辑工具栏时的都不挂（不在那儿，或者正被摆）。
#[test]
fn only_items_on_show_that_take_files_are_drop_targets() {
    use crate::shortcuts::ShortcutAction as A;
    use crate::toolbar::{ToolbarBar, ToolbarRow};
    use crate::view::toolbar_layout_tests::toolbar_drop_targets;

    let mut user_config = config::default_user_config();
    user_config
        .transfer_favorite_devices
        .push(favorite_device("PHONE", "Pixel"));
    let (mut browser, _) = FileBrowser::new(user_config);
    browser.main_window_width = 1200.0;
    browser.main_window_height = 700.0;
    let takes_files = [
        A::Delete,
        A::EditTags,
        A::CopyPath,
        A::FileProperties,
        A::OpenSelected,
        A::AddToFavorites,
    ];
    for (index, action) in takes_files.into_iter().enumerate() {
        browser.user_config.toolbars.insert(
            ToolbarItem::Button(ShortcutTarget::Builtin(action)),
            ToolbarBar::Bottom,
            ToolbarRow::First,
            index,
        );
    }
    // LocalSend 入口、收藏设备是侧栏那两种落点；收藏删掉了的设备不显示，也就不挂。
    for item in [
        ToolbarItem::LocalSend,
        ToolbarItem::LocalSendDevice("PHONE".to_owned()),
        ToolbarItem::LocalSendDevice("GONE".to_owned()),
    ] {
        browser
            .user_config
            .toolbars
            .insert(item, ToolbarBar::Top, ToolbarRow::First, 0);
    }
    let mut all = vec![
        FileDropTarget::LocalSendDevice("PHONE".to_owned()),
        FileDropTarget::LocalSend,
    ];
    all.extend(
        takes_files.map(|action| FileDropTarget::ToolbarButton(ShortcutTarget::Builtin(action))),
    );
    assert_eq!(
        toolbar_drop_targets(&browser),
        all,
        "the default buttons (navigation, views, panels) don't take files"
    );

    browser.main_window_width = 380.0;
    let shown = toolbar_drop_targets(&browser);
    assert!(!shown.is_empty() && shown.len() < all.len(), "{shown:?}");

    browser.main_window_width = 1200.0;
    drop(browser.update(Message::Toolbar(ToolbarMessage::CustomizeRequested)));
    assert!(toolbar_drop_targets(&browser).is_empty());
}

fn favorite_device(fingerprint: &str, alias: &str) -> crate::config::FavoriteTransferDevice {
    crate::config::FavoriteTransferDevice {
        fingerprint: fingerprint.to_owned(),
        alias: alias.to_owned(),
        custom_alias: false,
        address: None,
        device_type: Some("mobile".to_owned()),
        added_at: String::new(),
    }
}

fn opening(desktop_id: &str, files: &[&str], windows: usize) -> desktop_linux::DefaultOpening {
    desktop_linux::DefaultOpening {
        desktop_id: desktop_id.to_owned(),
        paths: files.iter().map(PathBuf::from).collect(),
        windows,
    }
}

fn planned(openings: &desktop_linux::DefaultOpenings) -> Message {
    Message::Toolbar(ToolbarMessage::DroppedFilesPlanned(Ok(openings.clone())))
}

/// 拖到「打开」上：一个程序一次收下的一堆文件算一个窗口；会开出 5 个以上窗口时先问。
#[test]
fn dropped_files_that_would_open_many_windows_wait_for_a_yes() {
    let directory = tempfile::tempdir().unwrap();
    let mut browser = browser_in(directory.path());
    let pictures = opening("viewer.desktop", &["/p/1.png", "/p/2.png", "/p/3.png"], 1);
    let few = desktop_linux::DefaultOpenings {
        by_application: vec![
            pictures.clone(),
            opening("editor.desktop", &["/t/1", "/t/2", "/t/3", "/t/4"], 4),
        ],
        without_default: Vec::new(),
    };
    drop(browser.update(planned(&few)));
    assert_eq!(
        browser.many_openings, None,
        "five windows open straight away"
    );

    let many = desktop_linux::DefaultOpenings {
        by_application: vec![
            pictures,
            opening(
                "editor.desktop",
                &["/t/1", "/t/2", "/t/3", "/t/4", "/t/5"],
                5,
            ),
        ],
        without_default: Vec::new(),
    };
    drop(browser.update(planned(&many)));
    assert_eq!(browser.many_openings.as_ref(), Some(&many));
    assert!(browser.main_window_dialog_is_open());
    browser.main_window_width = 1200.0;
    browser.main_window_height = 700.0;
    crate::view::toolbar_layout_tests::lay_out(&browser);
    assert!(browser.dismiss_overlay_layer().is_some());
    assert_eq!(browser.many_openings, None, "Esc opens nothing");

    drop(browser.update(planned(&many)));
    drop(browser.update(Message::Toolbar(ToolbarMessage::ManyOpeningsConfirmed)));
    assert_eq!(browser.many_openings, None);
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
