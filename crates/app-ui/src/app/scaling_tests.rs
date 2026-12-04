//! 规模不变量：画一帧、一次悬停、滚动、按键、单击、框选的开销不随条目数、选中数变大。
//!
//! 同一操作在小目录和大目录上各跑若干次取最短的一次，比两者的耗时。不随规模变的写法比值在 1 附近；
//! 每次把全部条目或全部选中过一遍的写法比值接近两者条数之比（这里 100）。固定开销大的操作会把比值
//! 拉低（多栏每帧复制整栏时只有 7 倍），所以门槛定得低，再要求绝对差也够大：几微秒的操作偶尔抖一下
//! 不算。取最短的一次，机器忙时也不会误报。
//!
//! "全选"一组只测保持大选中的操作：方向键、单击空白会把选中换成一项，清空本身是一次性的 O(选中)。
//! 按在已选中的项上不换选中（要拖走就是全部），算在里面。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bennu_theme::scroll_report::ScrollMotion;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use iced::{Point, Rectangle, Size};

use super::FileBrowser;
use crate::config;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, ColumnEntryBounds, Message, SelectionMarquee,
    SelectionMarqueePhase, SelectionMarqueeScrollAnchor, SelectionMarqueeSource,
};
use crate::shortcuts::{MoveExtent, MoveStep, SelectionMove};

const PANE: BrowserPaneId = BrowserPaneId::PRIMARY;
const SMALL: usize = 500;
const LARGE: usize = 50_000;
const REPEATS: usize = 15;
const MAX_RATIO: f64 = 3.0;
const MIN_GROWTH: Duration = Duration::from_micros(50);

fn path(index: usize) -> PathBuf {
    PathBuf::from(format!("/workspace/file-{index:06}.txt"))
}

fn entry(index: usize) -> DirectoryEntry {
    DirectoryEntry::new(
        path(index),
        FileKind::File,
        EntryMetadata {
            len: 10,
            ..EntryMetadata::default()
        },
        false,
        false,
        false,
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Selection {
    One,
    All,
}

fn browser(view_mode: BrowserViewMode, count: usize, selection: Selection) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().choose_view_mode(view_mode);
    browser.tab_mut().entries = (0..count).map(entry).collect::<Vec<_>>().into();
    browser.select_path(path(count / 2));
    if selection == Selection::All {
        // 从第一项扩到最后一项：选中全部，锚点在第一项，之后的 Shift+↑ 每次只少一项。
        browser.select_path(path(0));
        drop(browser.move_file_selection(SelectionMove {
            step: MoveStep::Last,
            extent: MoveExtent::FromAnchor,
        }));
        assert_eq!(browser.tab().selected_paths.len(), count);
    }
    browser
}

fn viewport() -> Rectangle {
    Rectangle::new(Point::new(200.0, 120.0), Size::new(900.0, 700.0))
}

fn scroll(view_mode: BrowserViewMode, offset: f32) -> Message {
    match view_mode {
        BrowserViewMode::List => {
            Message::ListScrolled(PANE, offset, viewport(), ScrollMotion::Moving)
        }
        BrowserViewMode::Icons => {
            Message::IconGridScrolled(PANE, offset, viewport(), ScrollMotion::Moving)
        }
        BrowserViewMode::Columns => Message::ColumnScrolled(
            PANE,
            PathBuf::from("/workspace"),
            offset,
            700.0,
            ScrollMotion::Moving,
        ),
    }
}

fn click(view_mode: BrowserViewMode, round: usize) -> Message {
    let target = path(20 + round % 2);
    match view_mode {
        BrowserViewMode::Columns => Message::ColumnEntryClicked(PANE, target),
        _ => Message::FlatEntryClicked(PANE, target),
    }
}

/// 框选一步：框住屏幕上前 30 项里的一半（每轮换一半，选中每次都变）。
fn marquee_step(browser: &mut FileBrowser, round: usize, preserve_existing: bool) {
    if browser.selection_marquee.is_none() {
        browser.selection_marquee = Some(SelectionMarquee {
            gesture_origin: Point::ORIGIN,
            start: Point::ORIGIN,
            current: Point::new(100.0, 100.0),
            source: SelectionMarqueeSource::PaneBlank,
            phase: SelectionMarqueePhase::Selecting,
            scroll_anchor: SelectionMarqueeScrollAnchor::List {
                pane_id: PANE,
                offset_y: 0.0,
            },
            base_selection: if preserve_existing {
                browser.tab().selected_paths.clone()
            } else {
                Default::default()
            },
            preserve_existing,
        });
    }
    let bounds = (0..30)
        .map(|row| ColumnEntryBounds {
            pane_id: PANE,
            path: path(row),
            bounds: Rectangle::new(
                Point::new(
                    if (row + round) % 2 == 0 { 10.0 } else { 300.0 },
                    row as f32,
                ),
                Size::new(20.0, 1.0),
            ),
        })
        .collect();
    drop(browser.update_selection_from_column_entry_bounds(bounds));
}

type Step = fn(&mut FileBrowser, BrowserViewMode, usize);

fn operations(selection: Selection) -> Vec<(&'static str, Step)> {
    let mut operations: Vec<(&'static str, Step)> = vec![
        ("view", |browser, _, _| {
            let window = browser.main_window;
            drop(browser.view(window));
        }),
        ("hover", |browser, _, round| {
            drop(browser.update(Message::EntryHovered(PANE, path(10 + round % 2))));
        }),
        ("pointer", |browser, _, round| {
            let window = browser.main_window;
            drop(browser.update(Message::CursorMoved {
                window,
                position: Point::new(400.0 + round as f32, 300.0),
            }));
        }),
        ("scroll", |browser, view_mode, round| {
            drop(browser.update(scroll(view_mode, round as f32 * 40.0)));
        }),
    ];
    match selection {
        Selection::One => operations.extend([
            (
                "key down",
                (|browser, _, _| {
                    drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::Down)));
                }) as Step,
            ),
            ("shift+down", |browser, _, _| {
                drop(browser.move_file_selection(SelectionMove {
                    step: MoveStep::Down,
                    extent: MoveExtent::FromAnchor,
                }));
            }),
            ("page down", |browser, _, _| {
                drop(browser.move_file_selection(SelectionMove::cursor(MoveStep::PageDown)));
            }),
            ("end", |browser, _, round| {
                let step = if round % 2 == 0 {
                    MoveStep::Last
                } else {
                    MoveStep::First
                };
                drop(browser.move_file_selection(SelectionMove::cursor(step)));
            }),
            ("type f", |browser, _, _| {
                drop(browser.jump_to_typed_name('f'));
            }),
            ("click", |browser, view_mode, round| {
                drop(browser.update(click(view_mode, round)));
            }),
            ("shift+click", |browser, view_mode, round| {
                browser.keyboard_modifiers = iced::keyboard::Modifiers::SHIFT;
                drop(browser.update(click(view_mode, round)));
                browser.keyboard_modifiers = iced::keyboard::Modifiers::empty();
            }),
            ("marquee", |browser, _, round| {
                marquee_step(browser, round, false)
            }),
        ]),
        Selection::All => operations.extend([
            (
                "shift+up",
                (|browser, _, _| {
                    drop(browser.move_file_selection(SelectionMove {
                        step: MoveStep::Up,
                        extent: MoveExtent::FromAnchor,
                    }));
                }) as Step,
            ),
            ("ctrl+marquee", |browser, _, round| {
                marquee_step(browser, round, true)
            }),
            // 按在已选中的项上（可能要拖走全部选中项）：松开之前选中不变。
            ("press selected", |browser, view_mode, round| {
                drop(browser.update(click(view_mode, round)));
            }),
            // 拖着全部选中项移动：每一步悬停一个落点、画一帧（拖起来那一下只做一次，不计时）。
            ("drag frame", |browser, view_mode, round| {
                if !browser
                    .file_drag
                    .as_ref()
                    .is_some_and(|drag| drag.is_dragging())
                {
                    drop(browser.update(click(view_mode, 0)));
                    drop(browser.update_file_drag(Point::new(500.0, 500.0)));
                    assert!(browser
                        .file_drag
                        .as_ref()
                        .is_some_and(|drag| drag.is_dragging()));
                }
                drop(browser.update(Message::EntryHovered(PANE, path(10 + round % 2))));
                let window = browser.main_window;
                drop(browser.view(window));
            }),
        ]),
    }
    operations
}

/// 先跑一次不计时（建缓存、索引），再取 `REPEATS` 次里最短的一次。
fn fastest(browser: &mut FileBrowser, view_mode: BrowserViewMode, step: Step) -> Duration {
    step(browser, view_mode, 0);
    (1..=REPEATS)
        .map(|round| {
            let started = Instant::now();
            step(browser, view_mode, round);
            started.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
fn frame_pointer_scroll_key_and_click_cost_do_not_grow_with_entries_or_selection() {
    let mut report = Vec::new();
    let mut failures = 0;
    for view_mode in [
        BrowserViewMode::List,
        BrowserViewMode::Icons,
        BrowserViewMode::Columns,
    ] {
        for selection in [Selection::One, Selection::All] {
            for (name, step) in operations(selection) {
                // 每个操作用新的窗格：前一个操作改过的选中、框选状态不带过来。
                let small = fastest(&mut browser(view_mode, SMALL, selection), view_mode, step);
                let large = fastest(&mut browser(view_mode, LARGE, selection), view_mode, step);
                let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-9);
                let failed = ratio > MAX_RATIO && large.saturating_sub(small) > MIN_GROWTH;
                failures += usize::from(failed);
                report.push(format!(
                    "{} {view_mode:?} {} {name}: {small:.1?} -> {large:.1?} (x{ratio:.1})",
                    if failed { "FAIL" } else { "ok  " },
                    if selection == Selection::All {
                        "all"
                    } else {
                        "one"
                    },
                ));
            }
        }
    }
    assert_eq!(failures, 0, "\n{}", report.join("\n"));
}

/// 挂采样器看某个操作在大目录上慢在哪（`bennu-perf/bin/probe-hotspots.sh`）。
/// `PROBE_VIEW`=List/Icons/Columns，`PROBE_SEL`=one/all，`PROBE_OP`=操作名，`PROBE_SECONDS`。
#[test]
#[ignore = "挂采样器手动跑"]
fn hotspot_probe() {
    let env = |key: &str, default: &str| std::env::var(key).unwrap_or_else(|_| default.into());
    let view_mode = match env("PROBE_VIEW", "List").as_str() {
        "Icons" => BrowserViewMode::Icons,
        "Columns" => BrowserViewMode::Columns,
        _ => BrowserViewMode::List,
    };
    let selection = if env("PROBE_SEL", "one") == "all" {
        Selection::All
    } else {
        Selection::One
    };
    let wanted = env("PROBE_OP", "key down");
    let seconds: f64 = env("PROBE_SECONDS", "5").parse().unwrap();
    let (_, step) = operations(selection)
        .into_iter()
        .find(|(name, _)| *name == wanted)
        .expect("known operation");
    let mut browser = browser(view_mode, LARGE * 2, selection);
    let started = Instant::now();
    let mut round = 0;
    while started.elapsed().as_secs_f64() < seconds {
        step(&mut browser, view_mode, round);
        round += 1;
    }
    println!("{round} rounds");
}
