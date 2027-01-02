//! 规模不变量：一帧、一次悬停、滚动、按键、单击、右键、开对话框的开销不随条目数、选中数变大。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use file_core::{DirectoryEntry, DirectoryMetadataResolver, EntryMetadata, FileKind};
use tondo::{
    Application, Axis, Canvas, DragOrigin, InputEvent, Key, KeyInput, Modifiers, PointerButton,
    ScrollDelta, Size, TransferKinds,
};
use tondo_ui::{List, MAIN_WINDOW};

use super::test_window::{Window, EVERY_VIEW, SIZE};
use super::MainShell;
use crate::app::archive_creation::ArchiveCreationMessage;
use crate::app::checksum::ChecksumMessage;
use crate::app::convert::ConvertMessage;
use crate::app::tags::TagMessage;
use crate::app::{FileBrowser, SuperBoxMessage};
use crate::model::{
    BatchRenameMessage, BatchRenameRuleKind, BrowserLocation, BrowserViewMode,
    DirectoryEntrySnapshot, FileGroupingMode, FolderDisplay, FolderDisplayMessage, ListingSource,
    Message, RememberedPlace,
};
use crate::shortcuts::ShortcutAction;
use crate::tondo_windows::SideWindow;

const REPEATS: usize = 7;
/// 盘上真有、平时没人动的文件夹：没有的话，后台一看它没了就退回上一级，量到一半选中的都没了。
const FOLDER: &str = "/usr";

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
        let tab = shell.browser.tab_mut();
        tab.location = BrowserLocation::Directory(PathBuf::from(FOLDER));
        tab.listing_source = Some(ListingSource::new(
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
            BrowserViewMode::List
            | BrowserViewMode::Icons
            | BrowserViewMode::Columns
            | BrowserViewMode::Compact
            | BrowserViewMode::Tiles
            | BrowserViewMode::Content => (60, 20 + 30 * row as i32),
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
    /// 后台备好、对话框开出来了。
    landed: fn(&FileBrowser) -> bool,
}

impl Operation {
    fn until(self, landed: fn(&FileBrowser) -> bool) -> Self {
        Self { landed, ..self }
    }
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

fn dismiss(window: &mut Window, _: usize) {
    window.run(Message::DismissFloating);
}

fn say(window: &mut Window, message: Message) {
    window.begin(|shell| shell.dispatch(message));
}

fn shortcut(window: &mut Window, action: ShortcutAction) {
    window.begin(move |shell| {
        let _runtime = shell.executor.enter();
        let task = shell.browser.invoke_shortcut(action);
        shell.spawn(task);
    });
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
    say(window, Message::BatchRename(message));
}

/// 记着一万个文件夹各自的显示方式。
fn remember_many_folders(window: &mut Window, round: usize) {
    if round > 0 {
        return;
    }
    window.change(|shell| {
        let default = shell.browser.default_display();
        let own = FolderDisplay {
            grouping: FileGroupingMode::Kind,
            ..default
        };
        for index in 0..10_000 {
            let folder = PathBuf::from(format!("/many/{}/{index}", index % 100));
            let place = RememberedPlace::Folder(folder.clone());
            let displays = &mut shell.browser.folder_displays;
            displays.remember(&place, own, default);
            displays.remember_for_subfolders(&folder, own, default);
        }
    });
}

fn operations(chosen: Chosen) -> Vec<Operation> {
    let operation = |name, prepare, step| Operation {
        name,
        prepare,
        step,
        landed: |_| true,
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
            operation("换视图", remember_many_folders, |window, round| {
                shortcut(
                    window,
                    match round % 2 {
                        0 => ShortcutAction::ListView,
                        _ => ShortcutAction::IconsView,
                    },
                );
            }),
            operation("换默认视图", remember_many_folders, |window, round| {
                let view_mode = match round % 2 {
                    0 => BrowserViewMode::Icons,
                    _ => BrowserViewMode::List,
                };
                let default = FolderDisplay {
                    view_mode,
                    ..window.browser().default_display()
                };
                let chosen = FolderDisplayMessage::DefaultChosen(default);
                say(window, Message::FolderDisplay(chosen));
            }),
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
            operation("压缩", dismiss, |window, _| {
                say(
                    window,
                    Message::ArchiveCreation(ArchiveCreationMessage::OpenSelected),
                );
            })
            .until(|browser| browser.archive_creation.is_some()),
            operation("转换", dismiss, |window, _| {
                say(window, Message::Convert(ConvertMessage::OpenSelected));
            }),
            operation("校验", dismiss, |window, _| {
                say(window, Message::Checksum(ChecksumMessage::OpenSelected));
            })
            .until(|browser| browser.checksum.is_some()),
            operation("编辑标签", dismiss, |window, _| {
                say(window, Message::Tags(TagMessage::SelectionEditorRequested));
            })
            .until(|browser| browser.tag_editor.is_some()),
            operation(
                "属性",
                |window, _| window.run(Message::SideWindowClosed(SideWindow::Properties)),
                |window, _| shortcut(window, ShortcutAction::FileProperties),
            )
            .until(|browser| browser.properties.is_some()),
            operation(
                "命令框打字",
                |window, round| {
                    if round == 0 {
                        shortcut(window, ShortcutAction::OpenSuperBox);
                    }
                },
                |window, round| {
                    say(
                        window,
                        Message::SuperBox(SuperBoxMessage::InputChanged(format!("> a{round}"))),
                    )
                },
            ),
            operation("复制路径", dismiss, |window, _| {
                say(window, Message::CopyPathSelected);
            }),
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

/// 收了这一下、画出下一帧各要多久，都取中间那一次；要在后台备一趟的，回来那一下也算，取慢的。
fn timed(window: &mut Window, operation: &Operation) -> (Duration, Duration) {
    let mut handled = Vec::new();
    let mut drawn = Vec::new();
    for round in 0..REPEATS {
        (operation.prepare)(window, round);
        let started = Instant::now();
        (operation.step)(window, round);
        let mut at = started.elapsed();
        window.paint();
        let mut painted = started.elapsed() - at;
        while !(operation.landed)(window.browser()) {
            window.work_for(Duration::from_millis(1));
            let started = Instant::now();
            window.woken();
            let taken_in = started.elapsed();
            window.paint();
            painted = painted.max(started.elapsed() - taken_in);
            at = at.max(taken_in);
        }
        handled.push(at);
        drawn.push(painted);
        window.settle();
    }
    handled.sort();
    drawn.sort();
    (handled[REPEATS / 2], drawn[REPEATS / 2])
}

/// 每样操作在 500 项和 10 万项上各要多久，超过一帧（4 毫秒）的标出来。只有优化构建的耗时有意义，所以平时
/// 不跑：`cargo test --profile fast -p app-ui --bins one_operation_fits_in_a_frame -- --ignored --nocapture`，
/// `OPERATION=批量改名` 只跑名字里带这几个字的，`VIEW=Compact` 只跑这种视图，`SCREEN=3840x2160` 换成这么大的窗口：
/// 紧凑这样的，一屏放得下一千多项。
#[test]
#[ignore = "只在优化构建里量"]
fn one_operation_fits_in_a_frame() {
    const BUDGET: Duration = Duration::from_millis(4);
    let asked = |name| std::env::var(name).unwrap_or_default();
    let (wanted, view) = (asked("OPERATION"), asked("VIEW"));
    let screen = match asked("SCREEN").split_once('x') {
        Some((width, height)) => Size {
            width: width.parse().expect("宽是个数"),
            height: height.parse().expect("高是个数"),
        },
        None => SIZE,
    };
    let window = |view_mode, count, chosen| {
        let mut window = window(view_mode, count, chosen);
        window.runtime.configure(MAIN_WINDOW, screen, 1.0);
        window.canvas = Canvas::new(screen.width, screen.height);
        window.settle();
        window
    };
    for view_mode in EVERY_VIEW {
        if !format!("{view_mode:?}").contains(&view) {
            continue;
        }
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

/// 一直做同一件事：各帧（收输入、重新描述、排版、画）平均、第 95 百分位、最慢多久。只量一下的看不出连着来时一帧帧
/// 压上来的活（滚过的每一列、每走一步都把看得见的重新描述一遍）。
fn kept_up(window: &mut Window, step: impl Fn(&mut Window, usize)) -> [Duration; 3] {
    const FRAMES: usize = 240;
    let mut frames: Vec<Duration> = (0..FRAMES)
        .map(|round| {
            let started = Instant::now();
            step(window, round);
            window.woken();
            window.paint();
            started.elapsed()
        })
        .collect();
    let mean = frames.iter().sum::<Duration>() / FRAMES as u32;
    frames.sort();
    [mean, frames[FRAMES * 95 / 100], frames[FRAMES - 1]]
}

/// 一直滚着、一直按着方向键，每种视图每帧要多久。跑法和 [`one_operation_fits_in_a_frame`] 一样，`VIEW`、`SCREEN` 也认。
#[test]
#[ignore = "只在优化构建里量"]
fn going_on_and_on_fits_in_a_frame() {
    let asked = |name| std::env::var(name).unwrap_or_default();
    let (view, screen) = (asked("VIEW"), asked("SCREEN"));
    let screen = screen.split_once('x').map_or(SIZE, |(width, height)| Size {
        width: width.parse().expect("宽是个数"),
        height: height.parse().expect("高是个数"),
    });
    for view_mode in EVERY_VIEW {
        if !format!("{view_mode:?}").contains(&view) {
            continue;
        }
        let mut window = window(view_mode, 100_000, Chosen::One);
        window.runtime.configure(MAIN_WINDOW, screen, 1.0);
        window.canvas = Canvas::new(screen.width, screen.height);
        window.settle();
        let (x, y) = window.row(5);
        let scrolled = kept_up(&mut window, |window, _| {
            window.input(InputEvent::PointerMoved { x, y });
            window.input(InputEvent::Scroll {
                x,
                y,
                axis: Axis::Vertical,
                delta: ScrollDelta::Pixels(12.0),
            });
        });
        println!(
            "{view_mode:?} 一直滚：平均 {:.2?}，95% {:.2?}，最慢 {:.2?}",
            scrolled[0], scrolled[1], scrolled[2]
        );
        window.settle();
        // 按住时大约每 8 帧重复一下。
        let held = kept_up(&mut window, |window, round| {
            if round % 8 == 0 {
                window.input(key(Key::Down));
            }
        });
        println!(
            "{view_mode:?} 一直往下：平均 {:.2?}，95% {:.2?}，最慢 {:.2?}",
            held[0], held[1], held[2]
        );
    }
}
