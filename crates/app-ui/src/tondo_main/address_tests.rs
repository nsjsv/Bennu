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
