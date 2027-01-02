use std::path::{Path, PathBuf};

use tondo::Application;
use tondo_ui::MAIN_WINDOW;

use crate::app::FileBrowser;
use crate::model::BrowserViewMode;
use crate::tondo_main::test_window::Window;

/// 底部那条上写着的字，从左到右。
fn written(window: &mut Window) -> Vec<String> {
    let bottom = f64::from(window.canvas.height()) - f64::from(super::BOTTOM_ROW_HEIGHT);
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let words = tree.nodes.iter().filter_map(|(_, node)| {
        let area = node.bounds().filter(|area| area.y0 >= bottom)?;
        Some((area.x0, node.label()?.to_owned()))
    });
    let mut words: Vec<_> = words.collect();
    words.sort_by(|one, other| one.0.total_cmp(&other.0));
    words.into_iter().map(|(_, words)| words).collect()
}

fn window(folder: &Path) -> Window {
    let mut window = Window::showing(BrowserViewMode::List, Vec::new());
    window.open_folder(folder.to_path_buf());
    window.work_until(|browser: &FileBrowser| {
        let status = browser.pane_status_strip_entries()[0];
        let mut entries = browser.tab().entries.iter();
        status.visible_files_total_size_bytes.is_some()
            && entries.all(|entry| entry.size_if_resolved().is_some())
    });
    window.settle();
    window
}

fn choose(window: &mut Window, chosen: Option<PathBuf>) {
    window.change(move |shell| {
        let tab = shell.browser.tab_mut();
        tab.selected_paths.clear();
        tab.selected_paths.extend(chosen);
    });
}

/// 没有的不写：只选了文件夹时没有文件的大小，没有隐藏文件时没有「0」。
#[test]
fn the_summary_leaves_out_what_there_is_none_of() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("sub")).unwrap();
    std::fs::write(folder.path().join("a.txt"), "abc").unwrap();
    let mut plain = window(folder.path());
    let has = |window: &mut Window, words: &str| {
        let written = written(window);
        assert!(written
            .iter()
            .all(|each| each != "-" && !each.starts_with("0 B")));
        written.iter().any(|each| each == words)
    };
    assert!(has(&mut plain, "3 B"));
    assert!(!has(&mut plain, "0"));
    choose(&mut plain, Some(folder.path().join("sub")));
    assert!(has(&mut plain, "1"));
    assert!(!has(&mut plain, "3 B"), "看着像文件夹有这么大");
    choose(&mut plain, Some(folder.path().join("a.txt")));
    assert!(has(&mut plain, "1 · 3 B / 3 B"));

    std::fs::write(folder.path().join(".hidden"), "").unwrap();
    let mut hiding = window(folder.path());
    assert!(has(&mut hiding, "1"), "藏着一个");
}
