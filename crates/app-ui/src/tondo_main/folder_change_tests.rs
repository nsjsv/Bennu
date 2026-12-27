//! 换了文件夹，那边用的是另一种视图：画面照样是过渡过去的，不跳。

use std::path::PathBuf;

use super::test_window::{Window, EVERY_VIEW};
use crate::app::FileBrowser;
use crate::model::{FolderDisplay, RememberedPlace};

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

#[test]
fn a_folder_seen_in_another_view_comes_in_without_a_jump() {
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
    for from in EVERY_VIEW {
        for to in EVERY_VIEW.into_iter().filter(|to| *to != from) {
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
                shell
                    .browser
                    .folder_displays
                    .remember(&there, display, default);
            });
            assert_eq!(window.browser().tab().view_mode(), from);

            let mut frames = vec![seen(&window)];
            window.open_folder(folder("there"));
            window.work_and_draw_until(arrived(folder("there")), |window| {
                window.frame();
                frames.push(seen(window));
            });
            for _ in 0..40 {
                window.frame();
                frames.push(seen(&window));
            }
            assert_eq!(window.browser().tab().view_mode(), to);
            let whole = difference(&frames[0], &frames[frames.len() - 1]);
            let steps = frames.windows(2).map(|pair| difference(&pair[0], &pair[1]));
            let steps = steps.collect::<Vec<_>>();
            let farthest = steps.iter().copied().max().unwrap();
            // 一刀切换过去的话，有一步就等于全部。
            assert!(farthest * 4 < whole * 3, "{from:?} → {to:?}：{steps:?}");
        }
    }
}
