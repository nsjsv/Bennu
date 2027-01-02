//! 找还在跳的：每样操作做一下，一帧帧比画面，哪一块是某一帧里突然变过去的就报出来。平时不跑：
//! `cargo test --profile fast -p app-ui --bin app-ui what_still_jumps -- --ignored --nocapture`，`OPERATION=` 只看名字里带
//! 这几个字的，`FRAMES=目录` 把那几帧存成图。

use std::path::{Path, PathBuf};

use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton};

use super::test_window::{Window, SIZE};
use crate::model::{
    BrowserViewMode, FileGroupingMode, FolderDisplayMessage, Message, RememberedPlace, SortChoice,
};
use crate::shortcuts::ShortcutAction;
use file_core::SortDirection;

/// 画面切成这么大的一块块来比（像素），每隔几个像素取一点。
const TILE: u32 = 20;
const STEP: u32 = 4;
/// 一块里平均每点变了这么多才算变了。
const VISIBLE: u64 = 10;
const FRAMES: usize = 45;

struct Operation {
    name: &'static str,
    view: BrowserViewMode,
    prepare: fn(&mut Window),
    step: fn(&mut Window),
}

fn shortcut(window: &mut Window, action: ShortcutAction) {
    window.begin(move |shell| {
        let _runtime = shell.executor.enter();
        let task = shell.browser.invoke_shortcut(action);
        shell.spawn(task);
    });
}

/// 正看着的文件夹换一种排法、分组。
fn arrange(window: &mut Window, how: fn(RememberedPlace) -> FolderDisplayMessage) {
    let here = window
        .browser()
        .tab()
        .current_directory()
        .expect("看着文件夹");
    let message = how(RememberedPlace::Folder(here.to_path_buf()));
    say(window, Message::FolderDisplay(message));
}

fn say(window: &mut Window, message: Message) {
    window.begin(move |shell| {
        let _runtime = shell.executor.enter();
        shell.dispatch(message);
    });
}

fn tap(window: &mut Window, ctrl: bool, key: Key, text: Option<&str>) {
    window.input(InputEvent::Key(KeyInput {
        key,
        text: text.map(str::to_owned),
        modifiers: Modifiers {
            ctrl,
            ..Modifiers::default()
        },
    }));
}

fn nothing(_: &mut Window) {}

/// 一个装着各种东西的文件夹。
fn furnished() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("临时目录");
    for folder in ["文档", "照片", "src", "音乐"] {
        std::fs::create_dir(root.path().join(folder)).expect("建文件夹");
        for index in 0..5 {
            let inside = root.path().join(folder).join(format!("里面 {index}.txt"));
            std::fs::write(inside, "x").expect("写文件");
        }
    }
    for index in 0..40 {
        let suffix = ["txt", "pdf", "zip", "rs", "mp3"][index % 5];
        let name = format!("文件 {index:02}.{suffix}");
        std::fs::write(root.path().join(name), vec![0; index * 997]).expect("写文件");
    }
    root
}

fn showing(root: &Path, view: BrowserViewMode) -> Window {
    let mut window = Window::showing(view, Vec::new());
    window.open_folder(root.into());
    let root = root.to_path_buf();
    window.work_until(move |browser| {
        let tab = browser.tab();
        tab.current_directory() == Some(&root) && tab.whole_shown_listing().is_some()
    });
    // 接着还会补文件信息、重读一遍、数文件夹里有几项：都到了再动手。
    for _ in 0..60 {
        window.work_for(std::time::Duration::from_millis(5));
        window.woken();
        window.frame();
    }
    window
}

/// 每一块里取的点。
fn tiles(window: &Window) -> Vec<Vec<[u8; 4]>> {
    let (across, down) = (SIZE.width / TILE, SIZE.height / TILE);
    let tiles = (0..down).flat_map(|y| (0..across).map(move |x| (x * TILE, y * TILE)));
    tiles
        .map(|(left, top)| {
            let ys = (top..top + TILE).step_by(STEP as usize);
            ys.flat_map(|y| {
                (left..left + TILE)
                    .step_by(STEP as usize)
                    .map(move |x| (x, y))
            })
            .map(|(x, y)| window.canvas.rgba_at(x, y))
            .collect()
        })
        .collect()
}

fn difference(one: &[[u8; 4]], other: &[[u8; 4]]) -> u64 {
    let pairs = one.iter().flatten().zip(other.iter().flatten());
    let sum: u64 = pairs
        .map(|(one, other)| u64::from(one.abs_diff(*other)))
        .sum();
    sum / one.len() as u64
}

fn report(operation: &Operation, root: &Path, save: Option<&Path>) {
    let mut window = showing(root, operation.view);
    (operation.prepare)(&mut window);
    window.settle();
    let mut seen = vec![tiles(&window)];
    let picture = |window: &Window| {
        image::RgbaImage::from_fn(SIZE.width, SIZE.height, |x, y| {
            image::Rgba(window.canvas.rgba_at(x, y))
        })
    };
    let mut pictures: Vec<_> = save.map(|_| picture(&window)).into_iter().collect();
    (operation.step)(&mut window);
    for _ in 0..FRAMES {
        window.work_for(std::time::Duration::from_millis(2));
        window.woken();
        window.frame();
        seen.push(tiles(&window));
        pictures.extend(save.map(|_| picture(&window)));
    }
    let last = seen.len() - 1;
    let changed: Vec<usize> = (0..seen[0].len())
        .filter(|tile| difference(&seen[0][*tile], &seen[last][*tile]) > VISIBLE)
        .collect();
    // 某一帧里走完了大半的那些块。
    let mut jumped: Vec<Vec<usize>> = vec![Vec::new(); last];
    for tile in &changed {
        let whole = difference(&seen[0][*tile], &seen[last][*tile]);
        let steps = seen
            .windows(2)
            .map(|pair| difference(&pair[0][*tile], &pair[1][*tile]));
        let (frame, most) = steps
            .enumerate()
            .max_by_key(|(_, step)| *step)
            .expect("有几帧");
        if 10 * most > 8 * whole {
            jumped[frame].push(*tile);
        }
    }
    let (frame, tiles) = jumped
        .iter()
        .enumerate()
        .max_by_key(|(_, tiles)| tiles.len())
        .expect("有几帧");
    let across = (SIZE.width / TILE) as usize;
    let sides = |of: fn(usize, usize) -> usize| {
        let at = tiles
            .iter()
            .map(move |tile| of(*tile, across) * TILE as usize);
        (
            at.clone().min().unwrap_or(0),
            at.max().unwrap_or(0) + TILE as usize,
        )
    };
    let (x, y) = (
        sides(|tile, across| tile % across),
        sides(|tile, across| tile / across),
    );
    let share = tiles.len() * 100 / changed.len().max(1);
    println!(
        "{} {:?} {}：变了 {} 块，第 {} 帧一下变过去 {} 块（{share}%），横 {:?} 竖 {:?}",
        if tiles.len() >= 4 && share >= 40 {
            "跳"
        } else {
            "  "
        },
        operation.view,
        operation.name,
        changed.len(),
        frame + 1,
        tiles.len(),
        x,
        y,
    );
    if let Some(folder) = save {
        for index in [0, 1, 2, 3, 4, 6, 8, 12, 20, last] {
            let name = format!("{:?}-{}-{index:02}.png", operation.view, operation.name);
            pictures[index].save(folder.join(name)).expect("存得下");
        }
    }
}

fn operations() -> Vec<Operation> {
    use BrowserViewMode::{Columns, Compact, Content, Gallery, Icons, List, Tiles};
    let operation = |name, view, prepare, step| Operation {
        name,
        view,
        prepare,
        step,
    };
    macro_rules! press {
        ($action:ident) => {
            |window: &mut Window| shortcut(window, ShortcutAction::$action)
        };
    }
    let choose: fn(&mut Window) = |window| {
        window.key(Key::Down);
        window.key(Key::Down);
    };
    let choose_file: fn(&mut Window) = |window| window.key(Key::End);
    let mut operations = Vec::new();
    for view in [List, Icons, Columns, Gallery, Compact, Tiles, Content] {
        operations.extend([
            operation("选下一个", view, choose, |window| {
                tap(window, false, Key::Down, None)
            }),
            operation("全选", view, choose, press!(SelectAll)),
            operation(
                "取消选中",
                view,
                |window| tap(window, true, Key::Other, Some("a")),
                |window| tap(window, false, Key::Escape, None),
            ),
            operation("改名", view, choose_file, press!(RenameSelected)),
            operation(
                "不改了",
                view,
                |window| {
                    window.key(Key::End);
                    shortcut(window, ShortcutAction::RenameSelected);
                },
                |window| tap(window, false, Key::Escape, None),
            ),
            operation("剪切", view, choose_file, press!(Cut)),
            operation("放大", view, nothing, press!(ZoomIn)),
            operation("显示隐藏文件", view, nothing, press!(ToggleHiddenFiles)),
            operation("反着排", view, nothing, |window| {
                arrange(window, |here| {
                    FolderDisplayMessage::SortChosen(
                        here,
                        SortChoice::Direction(SortDirection::Descending),
                    )
                })
            }),
            operation("分组", view, nothing, |window| {
                arrange(window, |here| {
                    FolderDisplayMessage::GroupingChosen(here, FileGroupingMode::Kind)
                })
            }),
        ]);
    }
    for view in [List, Icons] {
        operations.extend([
            operation("侧栏收起", view, nothing, press!(ToggleSidebar)),
            operation("右边面板", view, choose_file, press!(ToggleRightDock)),
            operation("信息面板", view, choose_file, press!(ToggleInfoPanel)),
            operation("分屏", view, nothing, press!(ToggleSplit)),
            operation("合上分屏", view, press!(ToggleSplit), press!(ToggleSplit)),
            operation("新标签", view, nothing, press!(NewTab)),
            operation("关标签", view, press!(NewTab), press!(CloseTab)),
            operation("换标签", view, press!(NewTab), press!(NextTab)),
            operation("搜索", view, nothing, press!(Search)),
            operation("改地址", view, nothing, press!(FocusPathInput)),
            operation("超级输入框", view, nothing, press!(OpenSuperBox)),
            operation("快捷键一览", view, nothing, press!(ShowShortcuts)),
            operation("终端", view, nothing, press!(ToggleTerminal)),
            operation("新建文件夹", view, nothing, press!(NewFolder)),
            operation("往上", view, nothing, press!(NavigateUp)),
            operation("彻底删除", view, choose_file, press!(DeletePermanently)),
            operation("打字跳转", view, nothing, |window| {
                tap(window, false, Key::Other, Some("s"))
            }),
            operation("悬停", view, nothing, |window| {
                window.input(InputEvent::PointerMoved { x: 500.0, y: 300.0 })
            }),
            operation("悬停侧栏", view, nothing, |window| {
                window.input(InputEvent::PointerMoved { x: 80.0, y: 200.0 })
            }),
            operation("右键", view, nothing, |window| {
                let (x, y) = (500.0, 300.0);
                window.input(InputEvent::PointerMoved { x, y });
                let button = PointerButton::Secondary;
                window.input(InputEvent::PointerPressed { x, y, button });
                window.input(InputEvent::PointerReleased { x, y, button });
            }),
        ]);
    }
    operations
}

#[test]
#[ignore = "用来找跳的，不是查对错"]
fn what_still_jumps() {
    let wanted = std::env::var("OPERATION").unwrap_or_default();
    let view = std::env::var("VIEW").unwrap_or_default();
    let save = std::env::var_os("FRAMES").map(PathBuf::from);
    for operation in operations() {
        let chosen = operation.name.contains(&wanted);
        if chosen && format!("{:?}", operation.view).contains(&view) {
            let root = furnished();
            report(&operation, root.path(), save.as_deref());
        }
    }
}
