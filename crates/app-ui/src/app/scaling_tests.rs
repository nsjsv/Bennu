//! 规模不变量：画一帧、一次悬停、滚动、按键、单击、框选的开销不随条目数、选中数变大。
//!
//! 同一操作在小目录和大目录上各跑若干次取最短的一次，比两者的耗时。不随规模变的写法比值在 1 附近；
//! 每次把全部条目或全部选中过一遍的写法比值接近两者条数之比（这里 100）。固定开销大的操作会把比值
//! 拉低（多栏每帧复制整栏时只有 7 倍），所以门槛定得低，再要求绝对差也够大：几微秒的操作偶尔抖一下
//! 不算。取最短的一次，机器忙时也不会误报。
//!
//! 目录里有文件变化（新建、删除）之后的那一帧也算在里面。变化本身允许把列表线性过几遍（插入、删除时
//! 挪数组、平移索引里的位置），另有一个测试管它：不超过把整个列表复制几遍的开销。
//!
//! "全选"一组只测保持大选中的操作：方向键、单击空白会把选中换成一项，清空本身是一次性的 O(选中)。
//! 按在已选中的项上不换选中（要拖走就是全部），算在里面。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bennu_theme::scroll_report::ScrollMotion;
use file_core::{
    DirectoryDiscovery, DirectoryEntry, DirectoryEntryChanges, DirectoryMetadataAvailability,
    DirectoryMetadataResolver, DiscoveredDirectoryEntry, EntryMetadata, FileKind,
    ResolvedEntryChange,
};
use iced::{Point, Rectangle, Size};

use super::FileBrowser;
use crate::config;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, ColumnEntryBounds, DirectoryCollectionPhase,
    DirectoryEntrySnapshot, DirectoryLoadRequest, FileGroupingMode, ListingSource, Message,
    PrebuiltDirectoryDiscovery, SelectionMarquee, SelectionMarqueePhase,
    SelectionMarqueeScrollAnchor, SelectionMarqueeSource,
};
use crate::shortcuts::{MoveExtent, MoveStep, SelectionMove};

const PANE: BrowserPaneId = BrowserPaneId::PRIMARY;
const SMALL: usize = 500;
const LARGE: usize = 50_000;
const REPEATS: usize = 15;
const MAX_RATIO: f64 = 3.0;
const MIN_GROWTH: Duration = Duration::from_micros(50);

const WORKSPACE: &str = "/workspace";

fn path(index: usize) -> PathBuf {
    PathBuf::from(format!("/workspace/file-{index:06}.txt"))
}

fn entry(index: usize) -> DirectoryEntry {
    entry_at(path(index))
}

fn entry_at(path: PathBuf) -> DirectoryEntry {
    DirectoryEntry::new(
        path,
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

#[derive(Clone, Copy, PartialEq, Debug)]
enum Selection {
    One,
    All,
}

fn browser(view_mode: BrowserViewMode, count: usize, selection: Selection) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from(WORKSPACE));
    browser.tab_mut().choose_view_mode(view_mode);
    // 和读完一个目录一样：按显示顺序的快照（编号、按路径找的索引都有）加列表来源，变化才合得进来。
    let entries = (0..count)
        .map(|index| entry(index).with_discovery_index(index))
        .collect::<DirectoryEntrySnapshot>()
        .in_directory(Path::new(WORKSPACE));
    entries.build_path_index();
    browser.tab_mut().entries = entries;
    browser.tab_mut().listing_source = Some(ListingSource::new(
        DirectoryMetadataResolver::new(PathBuf::from(WORKSPACE)),
        0,
        count,
    ));
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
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

/// 目录里有了变化：单数轮新建一个文件（排在中间），双数轮删掉它。
fn file_change(browser: &mut FileBrowser, round: usize) {
    let created = PathBuf::from(format!(
        "{WORKSPACE}/file-{:06}.new",
        25_000 + round.div_ceil(2)
    ));
    let change = if round % 2 == 1 {
        ResolvedEntryChange::Added(DiscoveredDirectoryEntry::from(&entry_at(created)))
    } else {
        ResolvedEntryChange::Removed { path: created }
    };
    drop(
        browser.update(Message::ObservedDirectoryChanges(DirectoryEntryChanges {
            directory: PathBuf::from(WORKSPACE),
            changes: vec![change],
        })),
    );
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

/// 先做好、不计时的那一步。
type Prepare = fn(&mut FileBrowser, usize);

/// 要先做一步（不计时）再量的操作：目录有了变化之后画的那一帧。
fn prepared_operations() -> Vec<(&'static str, Prepare, Step)> {
    vec![
        ("frame after file change", file_change, |browser, _, _| {
            let window = browser.main_window;
            drop(browser.view(window));
        }),
        // 重读整个目录（一下子变了太多、或按 F5）：后台读好、建好索引，界面线程只换上。
        ("directory reloaded", prepare_reload, |browser, _, _| {
            let (request, prebuilt) = RELOADED.take().expect("prepared");
            drop(browser.accept_directory_discovery(request, prebuilt));
        }),
    ]
}

/// 只在优化构建里量绝对耗时的：重读目录之后的第一帧要把选中统计整个重数一遍（条目记录都换了新的），
/// 和选中项数成正比，但只有一次。
fn one_off_operations() -> Vec<(&'static str, Prepare, Step)> {
    let mut operations = prepared_operations();
    operations.push(("frame after reload", reload, |browser, _, _| {
        let window = browser.main_window;
        drop(browser.view(window));
    }));
    operations
}

thread_local! {
    /// 后台读好的目录，准备好了等着计时换上。
    static RELOADED: std::cell::Cell<Option<(DirectoryLoadRequest, PrebuiltDirectoryDiscovery)>> =
        const { std::cell::Cell::new(None) };
}

/// 后台读到的（同样那些文件，记录是新的）：在测试里当场建。
fn prepare_reload(browser: &mut FileBrowser, _: usize) {
    let count = browser.tab().entries.len();
    let discovery = DirectoryDiscovery {
        path: PathBuf::from(WORKSPACE),
        // 和真的读目录一样，文件信息都还没补。
        entries: (0..count)
            .map(|index| {
                DiscoveredDirectoryEntry::from(&DirectoryEntry::new(
                    path(index),
                    FileKind::File,
                    EntryMetadata {
                        filesystem_availability: DirectoryMetadataAvailability::Pending,
                        identity_names_availability: DirectoryMetadataAvailability::Pending,
                        ..EntryMetadata::default()
                    },
                    false,
                    false,
                    false,
                ))
            })
            .collect(),
        order: (0..count).collect(),
        metadata_resolver: DirectoryMetadataResolver::new(PathBuf::from(WORKSPACE)),
        warnings: Vec::new(),
        hidden_entries: 0,
    };
    let request = browser.next_directory_load_request(PathBuf::from(WORKSPACE));
    // 和真的读目录一样：分组显示时分组键也在后台一起算好。
    let prebuilt = PrebuiltDirectoryDiscovery::build_replacing(discovery, &browser.tab().entries)
        .with_root_groups(browser.root_groups_request(PANE));
    RELOADED.set(Some((request, prebuilt)));
}

fn reload(browser: &mut FileBrowser, round: usize) {
    prepare_reload(browser, round);
    let (request, prebuilt) = RELOADED.take().expect("prepared");
    drop(browser.accept_directory_discovery(request, prebuilt));
    // 换下来的旧列表在后台线程释放，等它放完再量这一帧，别让两边抢同一个核。
    std::thread::sleep(Duration::from_millis(40));
}

fn nothing_to_prepare(_: &mut FileBrowser, _: usize) {}

/// 先跑一次不计时（建缓存、索引），再取 `REPEATS` 次里最短的一次。每次计时前先做 `prepare`。
fn fastest(
    browser: &mut FileBrowser,
    view_mode: BrowserViewMode,
    prepare: Prepare,
    step: Step,
) -> Duration {
    prepare(browser, 0);
    step(browser, view_mode, 0);
    (1..=REPEATS)
        .map(|round| {
            prepare(browser, round);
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
            let operations = operations(selection)
                .into_iter()
                .map(|(name, step)| (name, nothing_to_prepare as Prepare, step))
                .chain(prepared_operations());
            for (name, prepare, step) in operations {
                // 每个操作用新的窗格：前一个操作改过的选中、框选状态不带过来。
                let small = fastest(
                    &mut browser(view_mode, SMALL, selection),
                    view_mode,
                    prepare,
                    step,
                );
                let large = fastest(
                    &mut browser(view_mode, LARGE, selection),
                    view_mode,
                    prepare,
                    step,
                );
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

/// 目录里一个变化（合进来再画一帧）在大目录上多花的，不超过把整个列表复制 `LINEAR_PASSES` 遍。允许的
/// 都是一遍过的活：列表被选中共用时先复制一份句柄，合并时整段搬，平移索引里的位置，整字平移选中位图；
/// 分组显示时再平移分组键、按键把下标分到各组（调试版里合计 5–10 遍，测试并行跑满时量出来会多一两遍）。
/// 原来的整表重排、整份重建索引、按条目重排行流、逐个条目重新分组是 70 遍以上。拿同一台机器上复制
/// 一遍列表当尺子，机器快慢不影响。
#[test]
fn a_file_change_costs_at_most_a_few_linear_passes() {
    const LINEAR_PASSES: u32 = 12;
    let mut report = Vec::new();
    let mut failures = 0;
    let cases = [
        (BrowserViewMode::List, FileGroupingMode::None),
        (BrowserViewMode::Icons, FileGroupingMode::None),
        (BrowserViewMode::Columns, FileGroupingMode::None),
        // 分组显示：键跟着变化走，排行流、格子时按键分组只搬下标（一遍）。
        (BrowserViewMode::List, FileGroupingMode::Kind),
        (BrowserViewMode::Icons, FileGroupingMode::NameInitial),
    ];
    for (view_mode, grouping) in cases {
        for selection in [Selection::One, Selection::All] {
            // 变化合进来，再画一帧（行流、格子在这一帧重排）。
            let change = |browser: &mut FileBrowser, _: BrowserViewMode, round: usize| {
                file_change(browser, round);
                let window = browser.main_window;
                drop(browser.view(window));
            };
            let grouped = |count: usize| {
                let mut browser = browser(view_mode, count, selection);
                browser.user_config.file_grouping = grouping;
                browser.compute_root_groups_now();
                browser
            };
            let small = fastest(&mut grouped(SMALL), view_mode, nothing_to_prepare, change);
            let mut large_browser = grouped(LARGE);
            let large = fastest(&mut large_browser, view_mode, nothing_to_prepare, change);
            let one_pass = (0..REPEATS)
                .map(|_| {
                    let started = Instant::now();
                    drop(std::hint::black_box(large_browser.tab().entries.to_vec()));
                    started.elapsed()
                })
                .min()
                .unwrap();
            let growth = large.saturating_sub(small);
            let failed = growth > one_pass * LINEAR_PASSES;
            failures += usize::from(failed);
            report.push(format!(
                "{} {view_mode:?} {grouping:?} {selection:?}: {small:.1?} -> {large:.1?}, one pass {one_pass:.1?}",
                if failed { "FAIL" } else { "ok  " },
            ));
        }
    }
    assert_eq!(failures, 0, "\n{}", report.join("\n"));
}

/// 一次性的操作（重读目录、目录有变化、之后那一帧）在 10 万项上各要多久，超过一帧（4 毫秒）就挂。
/// 只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --release -p app-ui --bin app-ui --target-dir target/profiling <profiling 那几个 --config>
/// one_off_operations_fit_in_a_frame -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn one_off_operations_fit_in_a_frame() {
    const BUDGET: Duration = Duration::from_millis(4);
    const ENTRIES: usize = 100_000;
    let file_change_step: Step = |browser, _, round| file_change(browser, round);
    let mut report = Vec::new();
    let mut failures = 0;
    let cases = [
        (BrowserViewMode::List, FileGroupingMode::None),
        (BrowserViewMode::Icons, FileGroupingMode::None),
        (BrowserViewMode::Columns, FileGroupingMode::None),
        (BrowserViewMode::List, FileGroupingMode::Kind),
        (BrowserViewMode::Icons, FileGroupingMode::Size),
    ];
    for (view_mode, grouping) in cases {
        for selection in [Selection::One, Selection::All] {
            let operations = [(
                "file change",
                nothing_to_prepare as Prepare,
                file_change_step,
            )]
            .into_iter()
            .chain(one_off_operations());
            for (name, prepare, step) in operations {
                let mut browser = browser(view_mode, ENTRIES, selection);
                browser.user_config.file_grouping = grouping;
                browser.compute_root_groups_now();
                prepare(&mut browser, 0);
                step(&mut browser, view_mode, 0);
                let mut times = (1..=REPEATS)
                    .map(|round| {
                        prepare(&mut browser, round);
                        let started = Instant::now();
                        step(&mut browser, view_mode, round);
                        started.elapsed()
                    })
                    .collect::<Vec<_>>();
                times.sort();
                let (median, slowest) = (times[times.len() / 2], times[times.len() - 1]);
                let failed = median > BUDGET;
                failures += usize::from(failed);
                report.push(format!(
                    "{} {view_mode:?} {grouping:?} {selection:?} {name}: median {median:.2?}, slowest {slowest:.2?}",
                    if failed { "FAIL" } else { "ok  " },
                ));
            }
        }
    }
    println!("{}", report.join("\n"));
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
    let file_change_step: Step = |browser, _, round| file_change(browser, round);
    let (_, prepare, step) = operations(selection)
        .into_iter()
        .chain([("file change", file_change_step)])
        .map(|(name, step)| (name, nothing_to_prepare as Prepare, step))
        .chain(one_off_operations())
        .find(|(name, _, _)| *name == wanted)
        .expect("known operation");
    let mut browser = browser(view_mode, LARGE * 2, selection);
    let started = Instant::now();
    let mut round = 0;
    while started.elapsed().as_secs_f64() < seconds {
        prepare(&mut browser, round);
        step(&mut browser, view_mode, round);
        round += 1;
    }
    println!("{round} rounds");
}
