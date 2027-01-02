//! 换了文件夹，那边用的是另一种视图：画面照样是过渡过去的，不跳。

use std::path::PathBuf;

use super::test_window::{Window, EVERY_VIEW};
use crate::app::FileBrowser;
use crate::model::{BrowserViewMode, FolderDisplay, RememberedPlace};

/// 画面上每隔几个像素取一点。
fn seen(window: &Window) -> Vec<[u8; 4]> {
    let size = super::test_window::SIZE;
    let columns = (0..size.width).step_by(7);
    columns
        .flat_map(|x| (0..size.height).step_by(5).map(move |y| (x, y)))
        .map(|(x, y)| window.canvas.rgba_at(x, y))
        .collect()
}

fn difference(left: &[[u8; 4]], right: &[[u8; 4]]) -> u64 {
    let pairs = left.iter().flatten().zip(right.iter().flatten());
    pairs
        .map(|(left, right)| u64::from(left.abs_diff(*right)))
        .sum()
}

/// 从 `from` 视图看着的文件夹去用 `to` 视图看的另一个，那边的东西晚 `late` 帧才读到：画面一共变了多少，每一帧变了多少。
fn changes(from: BrowserViewMode, to: BrowserViewMode, late: usize) -> (u64, Vec<u64>) {
    let root = tempfile::tempdir().unwrap();
    let folder = |name: &str| root.path().join(name);
    for name in ["here", "there"] {
        std::fs::create_dir(folder(name)).unwrap();
        for index in 0..40 {
            std::fs::write(folder(name).join(format!("{name}-{index}.txt")), "").unwrap();
        }
    }
    let arrived = |folder: PathBuf| {
        move |browser: &FileBrowser| {
            let tab = browser.tab();
            tab.current_directory() == Some(&folder) && tab.whole_shown_listing().is_some()
        }
    };
    let mut window = Window::showing(from, Vec::new());
    window.open_folder(folder("here"));
    window.work_until(arrived(folder("here")));
    window.settle();
    let there = RememberedPlace::Folder(folder("there"));
    window.change(move |shell| {
        let default = shell.browser.default_display();
        let display = FolderDisplay {
            view_mode: to,
            ..default
        };
        let displays = &mut shell.browser.folder_displays;
        displays.remember(&there, display, default);
    });
    assert_eq!(window.browser().tab().view_mode(), from);

    let mut frames = vec![seen(&window)];
    let mut draw = |window: &mut Window, count| {
        for _ in 0..count {
            window.frame();
            frames.push(seen(window));
        }
    };
    window.open_folder(folder("there"));
    draw(&mut window, late);
    window.work_until(arrived(folder("there")));
    draw(&mut window, 40);
    assert_eq!(window.browser().tab().view_mode(), to);
    let whole = difference(&frames[0], &frames[frames.len() - 1]);
    let steps = frames.windows(2).map(|pair| difference(&pair[0], &pair[1]));
    (whole, steps.collect())
}

/// 一眨眼就读到的、晚一会儿的、晚得「正在读」都写出来了的，都一样。
#[test]
fn a_folder_seen_in_another_view_comes_in_without_a_jump() {
    let leave = |from: BrowserViewMode| {
        for to in EVERY_VIEW.into_iter().filter(|to| *to != from) {
            for late in [0, 8, 45] {
                let (whole, steps) = changes(from, to, late);
                let farthest = steps.iter().copied().max().unwrap();
                // 一刀切换过去的话，有一步就等于全部。新的马上就垫在底下，旧的字越少，这一步占得越多。
                assert!(
                    farthest * 8 < whole * 7,
                    "{from:?} → {to:?}，晚 {late} 帧：{steps:?}"
                );
            }
        }
    };
    // 一百多趟，分开跑快些。
    std::thread::scope(|scope| {
        for from in EVERY_VIEW {
            scope.spawn(move || leave(from));
        }
    });
}

/// 还没读到的时候原来看着的留着，画面不动；读到了再换。
#[test]
fn the_old_folder_stays_in_sight_until_the_new_one_is_read() {
    for view in [BrowserViewMode::List, BrowserViewMode::Icons] {
        let (whole, steps) = changes(view, view, 8);
        // 头一帧换的是地址栏那一行。
        let waiting: u64 = steps[1..8].iter().sum();
        assert!(waiting * 100 < whole, "{view:?}：{steps:?}");
    }
}
