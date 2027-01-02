use tondo::{Application, Key, PointerButton};
use tondo_ui::MAIN_WINDOW;

use super::*;
use crate::app::FileBrowser;
use crate::model::BrowserViewMode;
use crate::tondo_main::test_window::Window;

/// 点开两段中间的箭头：从现在在的那个文件夹起，往下一个、回车就换过去，不用先退回上一级。没点开之前不去读。
#[test]
fn the_arrow_between_two_segments_goes_to_a_folder_beside_this_one() {
    let root = tempfile::tempdir().unwrap();
    for folder in [
        "home/alpha",
        "home/beta",
        "home/gamma/inside",
        "home/.hidden",
    ] {
        std::fs::create_dir_all(root.path().join(folder)).unwrap();
    }
    std::fs::write(root.path().join("home/a file"), "").unwrap();
    let home = root.path().join("home");
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    window.open_folder(home.join("beta"));
    window.work_until(|browser| !browser.tab().directory_collection_phase.is_discovering());
    window.settle();
    assert_eq!(
        *window.browser().crumb_folders(&home),
        ListedFolders::Reading
    );

    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let arrow = (tree.nodes.iter())
        .find(|(_, node)| node.label() == Some(&*tr!("Folders in “%1”", "home")))
        .and_then(|(_, node)| node.bounds())
        .expect("home 和 beta 中间有箭头");
    let middle = ((arrow.x0 + arrow.x1) / 2.0, (arrow.y0 + arrow.y1) / 2.0);
    window.press(middle, PointerButton::Primary);
    let listed = |browser: &FileBrowser| browser.crumb_folders(&home).clone();
    window.work_until(|browser| listed(browser) != ListedFolders::Reading);
    window.settle();
    let ListedFolders::Folders(folders) = listed(window.browser()) else {
        panic!("读得了");
    };
    let names: Vec<_> = folders.iter().map(|folder| folder.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta", "gamma"]);

    window.key(Key::Down);
    window.key(Key::Enter);
    let gamma = BrowserLocation::Directory(home.join("gamma"));
    assert!(window.browser().tab().location == gamma);
}

/// 不显示隐藏文件，人却在一个隐藏的文件夹里：列着它、打着勾，别的隐藏的（点开头的、写在 `.hidden` 里的）还是不列。
#[test]
fn the_hidden_folder_one_is_in_is_listed_beside_the_others() {
    let root = tempfile::tempdir().unwrap();
    for folder in [".here", ".other", "listed", "plain"] {
        std::fs::create_dir(root.path().join(folder)).unwrap();
    }
    std::fs::write(root.path().join(".hidden"), "listed").unwrap();
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    let (parent, here) = (root.path().to_path_buf(), root.path().join(".here"));
    let opened = Message::CrumbFoldersOpened(parent.clone(), here);
    window.begin(|shell| {
        let _runtime = shell.executor.enter();
        shell.dispatch(opened);
    });
    window.work_until(|browser| *browser.crumb_folders(&parent) != ListedFolders::Reading);
    let ListedFolders::Folders(folders) = window.browser().crumb_folders(&parent) else {
        panic!("读得了");
    };
    let names: Vec<_> = folders.iter().map(|folder| folder.name.as_str()).collect();
    assert_eq!(names, [".here", "plain"]);
}

/// 列不下的只列正在的那个前后的，够着头、尾时也列满。
#[test]
fn a_crowd_of_folders_is_listed_around_the_one_here() {
    for (at, count, listed) in [
        (500, 1000, 350..650),
        (0, 1000, 0..300),
        (999, 1000, 700..1000),
        (3, 10, 0..10),
    ] {
        assert_eq!(listed_around(at, count), listed, "{at} / {count}");
    }
}
