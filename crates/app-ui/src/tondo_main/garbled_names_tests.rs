//! 满屏没见过的字（超长乱码名字）滚起来也不掉帧：没见过的字要找字体、排、光栅化，都在它头一次露面的那一帧里。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::{Axis, InputEvent, Key, KeyInput, Modifiers, ScrollDelta};
use tondo_ui::{List, MAIN_WINDOW};

use super::test_window::Window;
use super::MainShell;
use crate::model::{BrowserViewMode, DirectoryEntrySnapshot};

/// 每种一段码位：汉字、生僻汉字、假名、谚文、带符号的字母、西里尔、希伯来、阿拉伯、天城文、泰文、藏文、缅甸、数学、
/// 私用区、表情、楔形文字、叠在上面的符号、控制字符、没有定义的。
const RANGES: [(u32, u32); 19] = [
    (0x4E00, 0x9FFF),
    (0x20000, 0x2A6DF),
    (0x3041, 0x30FF),
    (0xAC00, 0xD7A3),
    (0x00C0, 0x024F),
    (0x0400, 0x04FF),
    (0x05D0, 0x05EA),
    (0x0620, 0x064A),
    (0x0905, 0x0939),
    (0x0E01, 0x0E3A),
    (0x0F40, 0x0FBC),
    (0x1000, 0x104F),
    (0x2200, 0x22FF),
    (0xE000, 0xF8FF),
    (0x1F300, 0x1F64F),
    (0x12000, 0x12399),
    (0x0300, 0x036F),
    (0x0001, 0x001F),
    (0xE0080, 0xE00FF),
];

/// 每次一样的随机数。
struct Dice(u64);

impl Dice {
    fn below(&mut self, sides: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        ((self.0 >> 33) % u64::from(sides)) as u32
    }

    /// 一个 255 字节的乱码名字，几个字一段地换文字。
    fn name(&mut self) -> String {
        let mut name = String::new();
        loop {
            let (first, last) = RANGES[self.below(RANGES.len() as u32) as usize];
            for _ in 0..=self.below(8) {
                let c = first + self.below(last - first + 1);
                let c = char::from_u32(c).expect("这些段里没有代理码位");
                if name.len() + c.len_utf8() > 255 {
                    return name;
                }
                name.push(c);
            }
        }
    }
}

fn window(view_mode: BrowserViewMode, count: usize) -> Window {
    let mut dice = Dice(1);
    let entries = (0..count)
        .map(|index| {
            DirectoryEntry::new(
                PathBuf::from(format!("/files/{}", dice.name())),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
            .with_discovery_index(index)
        })
        .collect::<DirectoryEntrySnapshot>()
        .in_directory(Path::new("/files"));
    entries.build_path_index();
    Window::showing(view_mode, entries)
}

/// 一路往下滚、一页一页翻，露面的全是没见过的名字：每一帧（收事件加画）多久。只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui --bins garbled_names_scroll -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn garbled_names_scroll_without_dropping_frames() {
    let started = Instant::now();
    for view_mode in [
        BrowserViewMode::List,
        BrowserViewMode::Icons,
        BrowserViewMode::Columns,
    ] {
        let mut window = window(view_mode, 18_000);
        println!("{view_mode:?} 打开 {:.1?}", started.elapsed());
        let area = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
        let (x, y) = (f64::from(area.x + 60), f64::from(area.y + 100));
        window.input(InputEvent::PointerMoved { x, y });
        window.settle();
        let mut report = |name: &str, rounds: usize, step: &dyn Fn(&mut Window)| {
            let mut frames = Vec::new();
            for _ in 0..rounds {
                for frame in 0..12 {
                    let at = Instant::now();
                    if frame == 0 {
                        step(&mut window);
                    }
                    window.frame();
                    frames.push(at.elapsed());
                }
            }
            frames.sort();
            let late = frames
                .iter()
                .filter(|frame| **frame > Duration::from_millis(4));
            println!(
                "  {name}：中间 {:.2?}，百里挑一 {:.2?}，最慢 {:.2?}，超过 4 毫秒的 {}/{}",
                frames[frames.len() / 2],
                frames[frames.len() * 99 / 100],
                frames[frames.len() - 1],
                late.count(),
                frames.len(),
            );
        };
        report("滚轮", 40, &|window| {
            window.input(InputEvent::Scroll {
                x,
                y,
                axis: Axis::Vertical,
                delta: ScrollDelta::Steps(3.0),
            });
        });
        report("翻页", 20, &|window| {
            window.input(InputEvent::Key(KeyInput {
                key: Key::PageDown,
                text: None,
                modifiers: Modifiers::default(),
            }));
        });
    }
}
