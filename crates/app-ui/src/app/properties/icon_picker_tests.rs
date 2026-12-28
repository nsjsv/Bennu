use std::collections::HashMap;
use std::path::Path;

use desktop_linux::IconContext;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::app::task_driving_tests::drive;
use crate::model::{FilePropertiesRequest, FilePropertiesTargetSet};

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

fn say(browser: &mut FileBrowser, message: FilePropertiesMessage) -> Task<Message> {
    let _runtime = crate::tondo_windows::test_window::executor().enter();
    browser.update(Message::FileProperties(message))
}

fn pick(browser: &mut FileBrowser, message: IconPickerMessage) -> Task<Message> {
    say(browser, FilePropertiesMessage::IconPicker(message))
}

fn picker(browser: &FileBrowser) -> Option<&IconPicker> {
    browser.properties.as_ref()?.icon_picker.as_ref()
}

fn themed(name: &str) -> FolderIcon {
    FolderIcon::Themed(name.into())
}

/// 开着窗口，两个图标都列出来了。
fn picking(folder: &Path) -> FileBrowser {
    let mut browser = looking_at(folder);
    drop(say(
        &mut browser,
        FilePropertiesMessage::FolderIconPickerRequested,
    ));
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

/// 开着时又看了别的文件夹的属性：窗口跟着没有，之前那次的回答不会写到后来的文件夹上。
#[tokio::test]
async fn a_late_answer_is_not_written_to_the_next_folder() {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut browser = picking(first.path());
    drop(say(
        &mut browser,
        FilePropertiesMessage::Requested(second.path().to_path_buf()),
    ));
    assert!(picker(&browser).is_none());

    let picture = Some("/home/me/trip.jpg".into());
    let late = pick(
        &mut browser,
        IconPickerMessage::PictureAnswered(Ok(picture)),
    );
    drive(&mut browser, late).await;

    for folder in [first, second] {
        let style = file_core::read_folder_style(folder.path()).unwrap();
        assert!(style.is_default());
    }
}

/// 没有别的地方在用图标主题时，开这个窗口才去读；不是照现在的主题列出来的不要。
#[test]
fn opening_the_window_reads_the_theme_and_lists_only_that_one() {
    let mut browser = looking_at(Path::new("/files/games"));
    assert!(!browser.uses_icon_theme());
    drop(say(
        &mut browser,
        FilePropertiesMessage::FolderIconPickerRequested,
    ));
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
