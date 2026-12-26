//! 规模不变量：一帧、一次悬停、滚动、按键、单击、右键、开对话框的开销不随条目数、选中数变大。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use file_core::{DirectoryEntry, DirectoryMetadataResolver, EntryMetadata, FileKind};
use tondo::{
    Axis, DragOrigin, InputEvent, Key, KeyInput, Modifiers, PointerButton, ScrollDelta,
    TransferKinds,
};
use tondo_ui::{List, MAIN_WINDOW};

use super::test_window::{Window, EVERY_VIEW};
use super::MainShell;
use crate::model::{
    BatchRenameMessage, BatchRenameRuleKind, BrowserViewMode, DirectoryEntrySnapshot,
    ListingSource, Message,
};

const REPEATS: usize = 7;
const FOLDER: &str = "/files";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Chosen {
    One,
    All,
}

/// 和读完一个目录一样：按显示顺序的快照（编号、按路径找的索引都有）加列表来源。
fn window(view_mode: BrowserViewMode, count: usize, chosen: Chosen) -> Window {
    let entries = (0..count)
        .map(|index| {
            DirectoryEntry::new(
                PathBuf::from(format!("{FOLDER}/file-{index:06}.txt")),
                FileKind::File,
                EntryMetadata {
                    len: 10,
                    ..EntryMetadata::default()
                },
                false,
            )
            .with_discovery_index(index)
        })
        .collect::<DirectoryEntrySnapshot>()
        .in_directory(Path::new(FOLDER));
    entries.build_path_index();
    let mut window = Window::showing(view_mode, entries);
    window.change(move |shell| {
        shell.browser.tab_mut().listing_source = Some(ListingSource::new(
            DirectoryMetadataResolver::new(PathBuf::from(FOLDER)),
            0,
            count,
        ));
    });
    let at = window.row(3);
    window.press(at, PointerButton::Primary);
    if chosen == Chosen::All {
        window.input(ctrl("a"));
        window.settle();
        assert_eq!(window.browser().tab().selected_paths.len(), count);
    }
    window
}

fn ctrl(letter: &str) -> InputEvent {
    InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some(letter.to_owned()),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    })
}

fn key(key: Key) -> InputEvent {
    InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    })
}

fn shift(key: Key) -> InputEvent {
    InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    })
}

impl Window {
    /// 第一个列表里顺着排的方向第 `row` 小格里的一点（格子按 30 点算，画廊那一条按 72，落在哪一项上不要紧，不同就行）。
    fn row(&self, row: usize) -> (f64, f64) {
        let area = self.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
        let (x, y) = match self.browser().tab().view_mode() {
            BrowserViewMode::Gallery => (36 + 72 * row as i32, 40),
            BrowserViewMode::List | BrowserViewMode::Icons | BrowserViewMode::Columns => {
                (60, 20 + 30 * row as i32)
            }
        };
        (f64::from(area.x + x), f64::from(area.y + y))
    }

    fn point_at(&mut self, row: usize) {
        let (x, y) = self.row(row);
        self.input(InputEvent::PointerMoved { x, y });
    }

    fn click(&mut self, button: PointerButton) {
        let (x, y) = self.row(3);
        self.input(InputEvent::PointerPressed { x, y, button });
        self.input(InputEvent::PointerReleased { x, y, button });
    }
}

struct Operation {
    name: &'static str,
    /// 计时前做好的（不算在里面）。
    prepare: fn(&mut Window, usize),
    step: fn(&mut Window, usize),
}

fn nothing(_: &mut Window, _: usize) {}

fn press_row(window: &mut Window, _: usize) {
    let (x, y) = window.row(3);
    let button = PointerButton::Primary;
    window.input(InputEvent::PointerMoved { x, y });
    window.input(InputEvent::PointerPressed { x, y, button });
}

fn drag_away(window: &mut Window) {
    let (x, y) = window.row(3);
    window.input(InputEvent::PointerMoved { x: x + 40.0, y });
}

/// 上一次开的菜单、对话框收起来；都没开时按 Esc 会把选中的放掉。
fn close(window: &mut Window, _: usize) {
    if window.menu_is_open() || window.browser().batch_rename.is_some() {
        window.key(Key::Escape);
    }
}

/// 批量改名开着，有一条在开头加字的规则。
fn open_batch_rename(window: &mut Window) {
    window.run(Message::BatchRename(BatchRenameMessage::OpenSelected));
    let add = BatchRenameMessage::AddRuleSelected(BatchRenameRuleKind::Insert);
    window.run(Message::BatchRename(add));
}

fn type_rename_text(window: &Window, round: usize) -> BatchRenameMessage {
    let state = window.browser().batch_rename.as_ref().expect("开着");
    BatchRenameMessage::InsertTextChanged(state.draft.rules[0].id, format!("a{round}"))
}

fn rename_message(window: &mut Window, message: BatchRenameMessage) {
    window.begin(|shell| shell.dispatch(Message::BatchRename(message)));
}

fn operations(chosen: Chosen) -> Vec<Operation> {
    let operation = |name, prepare, step| Operation {
        name,
        prepare,
        step,
    };
    let mut operations = vec![
        operation("悬停", nothing, |window, round| {
            window.point_at(5 + round % 2);
        }),
        operation(
            "滚动",
            |window, _| window.point_at(5),
            |window, round| {
                let (x, y) = window.row(5);
                let steps = if round % 2 == 0 { 3.0 } else { -3.0 };
                window.input(InputEvent::Scroll {
                    x,
                    y,
                    axis: Axis::Vertical,
                    delta: ScrollDelta::Steps(steps),
                });
            },
        ),
        operation(
            "右键",
            |window, _| {
                close(window, 0);
                window.work_until(|browser| !browser.many_chosen_not_looked_at());
                window.point_at(3);
                window.settle();
            },
            |window, _| window.click(PointerButton::Secondary),
        ),
        operation("复制", nothing, |window, _| window.input(ctrl("c"))),
        operation("剪切", nothing, |window, _| window.input(ctrl("x"))),
        operation("改名", close, |window, _| {
            window.input(key(Key::Function(2)));
        }),
        operation("全选", nothing, |window, _| window.input(ctrl("a"))),
        operation("Shift+往下", nothing, |window, _| {
            window.input(shift(Key::Down))
        }),
        operation("起拖", press_row, |window, _| drag_away(window)),
        operation(
            "拖着进窗口",
            |window, round| {
                window.send(InputEvent::DragLeft);
                press_row(window, round);
                drag_away(window);
            },
            |window, _| {
                let (x, y) = window.row(5);
                window.input(InputEvent::DragEntered {
                    x,
                    y,
                    offered: TransferKinds::FILES,
                    origin: DragOrigin::ThisApp,
                });
            },
        ),
    ];
    match chosen {
        Chosen::One => operations.extend([
            operation("往下", nothing, |window, _| window.input(key(Key::Down))),
            operation("翻页", nothing, |window, _| {
                window.input(key(Key::PageDown))
            }),
            operation("到头到尾", nothing, |window, round| {
                window.input(key(if round % 2 == 0 { Key::End } else { Key::Home }));
            }),
            operation("单击", |window, round| window.point_at(4 + round % 2), {
                |window, _| window.click(PointerButton::Primary)
            }),
        ]),
        Chosen::All => operations.extend([
            operation(
                "批量改名打字",
                |window, round| {
                    if round == 0 {
                        open_batch_rename(window);
                    }
                },
                |window, round| {
                    let typed = type_rename_text(window, round);
                    rename_message(window, typed);
                },
            ),
            operation(
                "批量改名应用",
                |window, round| {
                    window.input(ctrl("a"));
                    open_batch_rename(window);
                    let typed = type_rename_text(window, round);
                    window.run(Message::BatchRename(typed));
                },
                |window, _| rename_message(window, BatchRenameMessage::Apply),
            ),
            operation("删除", nothing, |window, _| {
                window.input(key(Key::Delete))
            }),
            operation("取消选中", |window, _| window.send(ctrl("a")), {
                |window, _| window.input(key(Key::Escape))
            }),
        ]),
    }
    operations
}

/// 收了这一下、画出下一帧各要多久，都取中间那一次。
fn timed(window: &mut Window, operation: &Operation) -> (Duration, Duration) {
    let mut handled = Vec::new();
    let mut drawn = Vec::new();
    for round in 0..REPEATS {
        (operation.prepare)(window, round);
        let started = Instant::now();
        (operation.step)(window, round);
        let at = started.elapsed();
        window.frame();
        handled.push(at);
        drawn.push(started.elapsed() - at);
        window.settle();
    }
    handled.sort();
    drawn.sort();
    (handled[REPEATS / 2], drawn[REPEATS / 2])
}

/// 每样操作在 500 项和 10 万项上各要多久，超过一帧（4 毫秒）的标出来。只有优化构建的耗时有意义，所以平时
/// 不跑：`cargo test --profile fast -p app-ui --bins one_operation_fits_in_a_frame -- --ignored --nocapture`，
/// `OPERATION=批量改名` 只跑名字里带这几个字的。
#[test]
#[ignore = "只在优化构建里量"]
fn one_operation_fits_in_a_frame() {
    const BUDGET: Duration = Duration::from_millis(4);
    let wanted = std::env::var("OPERATION").unwrap_or_default();
    for view_mode in EVERY_VIEW {
        for chosen in [Chosen::One, Chosen::All] {
            for operation in operations(chosen) {
                if !operation.name.contains(&wanted) {
                    continue;
                }
                let few = timed(&mut window(view_mode, 500, chosen), &operation);
                let many = timed(&mut window(view_mode, 100_000, chosen), &operation);
                let slow = many.0 > BUDGET || many.1.saturating_sub(few.1) > BUDGET;
                println!(
                    "{} {view_mode:?} {chosen:?} {}: 处理 {:.2?} -> {:.2?}，画 {:.2?} -> {:.2?}",
                    if slow { "慢" } else { "  " },
                    operation.name,
                    few.0,
                    many.0,
                    few.1,
                    many.1,
                );
            }
        }
    }
}
