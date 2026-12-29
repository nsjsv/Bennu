//! 文件图标换一种画法不拖慢滚动：系统图标主题里的要到后台找、解，露面的那一帧只拿现成的。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bennu_theme::file_icons::FileIconStyle;
use desktop_linux::IconTheme;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::{Axis, InputEvent, ScrollDelta};
use tondo_ui::{List, MAIN_WINDOW};

use super::preview_window::tests::shell;
use super::test_window::{Window, EVERY_VIEW};
use super::MainShell;
use crate::model::{BrowserViewMode, DirectoryEntrySnapshot, Message};

const EXTENSIONS: [&str; 24] = [
    "png", "jpg", "svg", "mp4", "mkv", "mp3", "flac", "pdf", "txt", "md", "rs", "py", "sh", "json",
    "html", "css", "zip", "tar.gz", "iso", "ttf", "odt", "xlsx", "pptx", "AppImage",
];

fn window(view_mode: BrowserViewMode) -> Window {
    let entries = (0..18_000)
        .map(|index| {
            let (kind, name) = match index % 25 {
                0 => (FileKind::Directory, format!("folder {index}")),
                kind => (
                    FileKind::File,
                    format!("file {index}.{}", EXTENSIONS[kind - 1]),
                ),
            };
            DirectoryEntry::new(
                PathBuf::from("/files").join(name),
                kind,
                EntryMetadata::default(),
                false,
            )
            .with_discovery_index(index)
        })
        .collect::<DirectoryEntrySnapshot>()
        .in_directory(Path::new("/files"));
    entries.build_path_index();
    let mut shell = shell();
    // 解图标要和解码进程来回传，测试窗口自带的运行时只会等时间。
    shell.executor = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("测试里建得起运行时")
        .into();
    Window::of(shell, view_mode, entries)
}

/// 三种图标各一路往下滚：每一帧（收事件加画）多久。只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui --bins every_icon_style_scrolls -- --ignored --nocapture`，
/// `ICON_THEME` 给一个装着的主题。解码程序要和测试程序放在一起。
#[test]
#[ignore = "只在优化构建里量"]
fn every_icon_style_scrolls_equally_fast() {
    let theme = std::env::var("ICON_THEME").expect("ICON_THEME 给一个装着的主题");
    let theme = Arc::new(IconTheme::load(Some(&theme)));
    println!("主题 {:?}", theme.name());
    for view_mode in EVERY_VIEW {
        for style in FileIconStyle::ALL {
            let mut window = window(view_mode);
            let theme = Arc::clone(&theme);
            window.run(Message::FileIconStyleSelected(style));
            window.change(move |shell| shell.pictures.system_icons.follow(Some(&theme)));
            let area = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
            let (x, y) = (f64::from(area.x + 60), f64::from(area.y + 100));
            window.input(InputEvent::PointerMoved { x, y });
            window.settle();
            let mut frames = Vec::new();
            for _ in 0..60 {
                for frame in 0..12 {
                    window.work_for(Duration::from_millis(1));
                    let at = Instant::now();
                    if frame == 0 {
                        window.input(InputEvent::Scroll {
                            x,
                            y,
                            axis: Axis::Vertical,
                            delta: ScrollDelta::Steps(3.0),
                        });
                    }
                    window.woken();
                    window.frame();
                    frames.push(at.elapsed());
                }
            }
            let total: Duration = frames.iter().sum();
            frames.sort();
            println!(
                "{view_mode:?} {style:?}：平均 {:.2?}，中间 {:.2?}，百里挑一 {:.2?}，最慢 {:.2?}",
                total / frames.len() as u32,
                frames[frames.len() / 2],
                frames[frames.len() * 99 / 100],
                frames[frames.len() - 1],
            );
        }
    }
}
