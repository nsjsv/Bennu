use std::collections::HashMap;
use std::path::Path;

use desktop_linux::IconContext;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::app::launcher_editing::{LauncherEdit, LauncherEditing, LauncherMessage};
use crate::app::task_driving_tests::drive;
use crate::model::{
    FilePropertiesMessage, FilePropertiesRequest, FilePropertiesState, FilePropertiesTargetSet,
};
use crate::tondo_windows::WindowsSnapshot;

/// 属性窗口开着，看的是 `folder`。
fn looking_at(folder: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let request = FilePropertiesRequest {
        targets: FilePropertiesTargetSet::single(folder.to_path_buf()),
        generation: 1,
    };
    browser.properties = Some(FilePropertiesState::loading(
        request,
        CancellationToken::new(),
    ));
    browser
}

fn say(browser: &mut FileBrowser, message: Message) -> Task<Message> {
    let _runtime = crate::tondo_windows::test_window::executor().enter();
    browser.update(message)
}

fn pick(browser: &mut FileBrowser, message: IconPickerMessage) -> Task<Message> {
    say(browser, Message::IconPicker(message))
}

/// 换成看 `folder` 的属性。
fn look_at(browser: &mut FileBrowser, folder: &Path) {
    let requested = FilePropertiesMessage::Requested(folder.to_path_buf());
    drop(say(browser, Message::FileProperties(requested)));
}

fn ask_for(browser: &mut FileBrowser, used_for: IconUse) {
    drop(say(browser, Message::IconPickerRequested(used_for)));
}

fn picker(browser: &FileBrowser) -> Option<&IconPicker> {
    browser.icon_picker()
}

fn themed(name: &str) -> ChosenIcon {
    ChosenIcon::Themed(name.into())
}

/// 开着窗口，两个图标都列出来了。
fn picking(folder: &Path) -> FileBrowser {
    let mut browser = looking_at(folder);
    ask_for(&mut browser, IconUse::Folder);
    let theme = Arc::new(IconTheme::load(None));
    drop(browser.update(Message::SystemIconThemeChanged(Arc::clone(&theme))));
    let icons = HashMap::from([
        ("folder-music".to_owned(), IconContext::Places),
        ("camp".to_owned(), IconContext::Applications),
    ]);
    let catalog = Arc::new(IconCatalog::new(Vec::new(), icons));
    drop(pick(
        &mut browser,
        IconPickerMessage::Listed(theme, Ok(catalog)),
    ));
    browser
}

#[tokio::test]
async fn the_chosen_icon_is_written_and_the_window_closes() {
    let folder = tempfile::tempdir().unwrap();
    let mut browser = picking(folder.path());
    assert_eq!(picker(&browser).unwrap().shown.order.len(), 2);

    let chosen = pick(&mut browser, IconPickerMessage::Chosen(themed("camp")));
    drive(&mut browser, chosen).await;

    assert!(picker(&browser).is_none());
    let style = file_core::read_folder_style(folder.path()).unwrap();
    assert_eq!(style.icon, Some(themed("camp")));
}

/// 选图片的对话框还开着，又看了别的文件夹的属性、又给它开了窗口：之前那次挑来的图片哪个都不写。
#[tokio::test]
async fn a_late_picture_is_not_written_to_the_next_folder() {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut browser = picking(first.path());
    let asked_by = picker(&browser).unwrap().opening;
    look_at(&mut browser, second.path());
    assert!(picker(&browser).is_none(), "换了目标，窗口跟着没有");

    for reopened in [false, true] {
        if reopened {
            ask_for(&mut browser, IconUse::Folder);
        }
        let picture = Ok(Some("/home/me/trip.jpg".into()));
        let late = IconPickerMessage::PictureAnswered(asked_by, picture);
        let late = pick(&mut browser, late);
        drive(&mut browser, late).await;
        assert_eq!(picker(&browser).is_some(), reopened);
    }
    for folder in [first, second] {
        let style = file_core::read_folder_style(folder.path()).unwrap();
        assert!(style.is_default());
    }
}

const PROGRAM: &str = "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\n\
                       Icon=camp.png\nActions=new;\n\
                       [Desktop Action new]\nName=New Window\nExec=editor --new\n";

/// 开着编辑启动器的框。
fn editing_launcher() -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let launcher = desktop_linux::Launcher::read(PROGRAM, None).unwrap();
    let path = std::path::PathBuf::from("/files/editor.desktop");
    browser.launcher_editing = Some(LauncherEditing::new(path.clone(), path, launcher));
    browser
}

fn launcher(browser: &FileBrowser) -> &desktop_linux::Launcher {
    &browser.launcher_editing.as_ref().unwrap().launcher
}

/// 没有别的小窗口开着时，窗口也出得来。
#[test]
fn the_window_opens_on_its_own() {
    let mut browser = editing_launcher();
    assert!(WindowsSnapshot::of(&browser).is_none());
    ask_for(&mut browser, IconUse::Launcher);
    let snapshot = WindowsSnapshot::of(&browser).expect("窗口开着");
    assert_eq!(snapshot.open_windows(), [SideWindow::IconPicker]);
}

/// 启动器里主题图标写名字，图片写路径；它的快捷操作各写各的。
#[test]
fn a_launcher_and_its_shortcuts_get_the_name_or_the_path() {
    let mut browser = editing_launcher();
    ask_for(&mut browser, IconUse::Launcher);
    assert_eq!(picker(&browser).unwrap().selected, Some(themed("camp")));
    let picture = ChosenIcon::Picture("/home/me/trip.jpg".into());
    drop(pick(&mut browser, IconPickerMessage::Chosen(picture)));
    assert!(picker(&browser).is_none());
    assert_eq!(launcher(&browser)[LauncherText::Icon], "/home/me/trip.jpg");

    let shortcut = IconUse::LauncherShortcut("new".to_owned());
    ask_for(&mut browser, shortcut.clone());
    assert_eq!(picker(&browser).unwrap().selected, None);
    drop(pick(
        &mut browser,
        IconPickerMessage::Chosen(themed("document-new")),
    ));
    assert_eq!(launcher(&browser).shortcuts[0].icon, "document-new");
    assert_eq!(launcher(&browser)[LauncherText::Icon], "/home/me/trip.jpg");

    // 给它挑着时这一项快捷操作删了：窗口跟着没有。
    ask_for(&mut browser, shortcut);
    let removed = LauncherEdit::ShortcutRemoved("new".to_owned());
    let removed = Message::Launcher(LauncherMessage::Edited(removed));
    drop(say(&mut browser, removed));
    assert!(picker(&browser).is_none());
}

/// 窗口只有一个：给启动器挑着时又去给文件夹挑，就换成给文件夹挑，挑的不落到启动器上。
#[tokio::test]
async fn asking_for_another_use_turns_the_one_window_to_it() {
    let folder = tempfile::tempdir().unwrap();
    let mut browser = editing_launcher();
    browser.properties = looking_at(folder.path()).properties;
    ask_for(&mut browser, IconUse::Launcher);
    let first = picker(&browser).unwrap().opening;
    ask_for(&mut browser, IconUse::Launcher);
    assert_eq!(picker(&browser).unwrap().opening, first, "还是那一个");

    ask_for(&mut browser, IconUse::Folder);
    assert_ne!(picker(&browser).unwrap().opening, first);
    let chosen = pick(&mut browser, IconPickerMessage::Chosen(themed("camp")));
    drive(&mut browser, chosen).await;
    assert!(picker(&browser).is_none());
    assert_eq!(launcher(&browser)[LauncherText::Icon], "camp.png");
    let style = file_core::read_folder_style(folder.path()).unwrap();
    assert_eq!(style.icon, Some(themed("camp")));
}

/// 没有别的地方在用图标主题时，开这个窗口才去读；不是照现在的主题列出来的不要。
#[test]
fn opening_the_window_reads_the_theme_and_lists_only_that_one() {
    let mut browser = looking_at(Path::new("/files/games"));
    assert!(!browser.uses_icon_theme());
    ask_for(&mut browser, IconUse::Folder);
    assert!(browser.uses_icon_theme());

    let empty = Arc::new(IconCatalog::new(Vec::new(), HashMap::new()));
    let other = Arc::new(IconTheme::load(None));
    drop(pick(
        &mut browser,
        IconPickerMessage::Listed(other, Ok(empty)),
    ));
    assert_eq!(picker(&browser).unwrap().icons, PickableIcons::Listing);
}

/// 筛掉了选中的：还记着，但不算选着；搜的字删掉又回来。
#[test]
fn an_icon_filtered_out_is_not_the_chosen_one_until_it_shows_again() {
    let mut browser = picking(Path::new("/files/games"));
    drop(pick(
        &mut browser,
        IconPickerMessage::Selected(Some(themed("camp"))),
    ));
    let mut selected_while = |query: &str| {
        drop(pick(
            &mut browser,
            IconPickerMessage::QueryChanged(query.to_owned()),
        ));
        picker(&browser).unwrap().selected_at
    };
    assert_eq!(selected_while(""), Some(1));
    assert_eq!(selected_while("music"), None);
    assert_eq!(selected_while("ca"), Some(0));
}
