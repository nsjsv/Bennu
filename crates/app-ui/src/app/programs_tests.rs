use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;
use crate::app::selection::choose_listed_file;
use crate::app::Modal;
use crate::model::BrowserLocation;

fn browser_in(directory: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(directory.to_path_buf());
    browser
}

#[test]
fn a_double_clicked_program_is_asked_about_until_it_is_answered() {
    let mut browser = browser_in(Path::new("/downloads"));
    let program = OfferedProgram {
        path: PathBuf::from("/downloads/Tool.AppImage"),
        needs_permission: true,
    };
    let offer = Message::Program(ProgramMessage::Offered(program));

    drop(browser.update(offer.clone()));
    assert!(matches!(browser.modal(), Some(Modal::RunProgram(_))));
    assert!(browser.main_window_dialog_is_open());
    drop(browser.dismiss_floating());
    assert!(browser.modal().is_none());

    drop(browser.update(offer));
    let running = browser.update(Message::Program(ProgramMessage::OfferAccepted));
    assert!(running.into_stream().is_some());
    assert!(browser.modal().is_none());
}

#[test]
fn only_files_that_may_run_can_be_run_from_the_menu() {
    let folder = tempfile::tempdir().unwrap();
    let mut browser = browser_in(folder.path());
    let mut runnable = |name: &str, mode: u32| {
        let path = folder.path().join(name);
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        choose_listed_file(&mut browser, &path);
        browser.is_runnable(&path)
    };

    assert!(runnable("no-extension", 0o755));
    assert!(!runnable("no-extension", 0o644));
    // Windows 的盘上什么都有执行权限，照片不能跟着多出「运行」。
    assert!(!runnable("photo.png", 0o755));
    if MimeDatabase::system().is_subclass("application/x-perl", EXECUTABLE) {
        assert!(runnable("script.pl", 0o755));
    }
}
