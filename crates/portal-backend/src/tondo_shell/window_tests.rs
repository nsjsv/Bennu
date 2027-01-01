//! 整个选择窗：真的排版、画、收按键和指针。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use file_core::entry::{DirectoryEntry, EntryMetadata, FileKind};
use tondo::{
    Application, Axis, Canvas, Damage, FrameContext, InputEvent, Key, KeyInput, Modifiers,
    PointerButton, ScrollDelta, Size,
};
use tondo_ui::{Runtime, WindowId};

use super::PortalShell;
use crate::picker_request::{PickerKind, PickerRequestSpec};
use crate::picker_session::{
    DirectoryScanResult, DisplayChoices, PickerSession, PickerViewMode, SessionMessage,
};

const SIZE: Size = Size {
    width: 1200,
    height: 800,
};
const WINDOW: WindowId = 1;
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ctrl: false,
    alt: false,
    logo: false,
};
const CTRL: Modifiers = Modifiers {
    shift: false,
    ctrl: true,
    alt: false,
    logo: false,
};

/// 一个开着的选择窗。
struct Picker {
    runtime: Runtime<PortalShell>,
    canvas: Canvas,
    now: Instant,
    /// 文件夹里读到的。
    listed: DirectoryScanResult,
}

impl Picker {
    /// 看着 `/files`，里面读到了 `names`（文件夹名字后面带 `/`）。
    fn showing(kind: PickerKind, view: PickerViewMode, names: &[String]) -> Self {
        Self::showing_in(PathBuf::from("/files"), kind, view, names)
    }

    fn showing_in(
        folder: PathBuf,
        kind: PickerKind,
        view: PickerViewMode,
        names: &[String],
    ) -> Self {
        let spec = PickerRequestSpec::from_options(kind, "", &Default::default());
        let (reply, _) = tokio::sync::oneshot::channel();
        let mut session = PickerSession::new(
            &spec,
            "/req/window".to_owned(),
            folder.clone(),
            DisplayChoices::viewing(view),
            reply,
        );
        let entries = names
            .iter()
            .map(|name| {
                let kind = match name.ends_with('/') {
                    true => FileKind::Directory,
                    false => FileKind::File,
                };
                let path = folder.join(name.trim_end_matches('/'));
                DirectoryEntry::new(path, kind, EntryMetadata::default(), false)
            })
            .collect();
        let listed = DirectoryScanResult {
            location: session.location().clone(),
            outcome: Ok(crate::picker_session::scan::DirectoryScanOutcome {
                entries,
                ..Default::default()
            }),
        };
        session.update(SessionMessage::ScanReady(Box::new(listed.clone())));
        let mut daemon = crate::test_daemon();
        daemon
            .windows
            .insert(bennu_ui_types::window::Id::unique(), session);
        let executor = tokio::runtime::Runtime::new().expect("build runtime");
        // 窗口一开就要监视文件夹，那是 tokio 的活。
        let tasks = executor.handle().clone();
        let _entered = tasks.enter();
        let mut shell = PortalShell::new(daemon, executor, 1.0, false);
        shell.windows.follow(&shell.daemon);
        let mut runtime = Runtime::new(shell);
        runtime.set_waker(Arc::new(|| {}));
        runtime.configure(WINDOW, SIZE, 1.0);
        let mut picker = Self {
            runtime,
            canvas: Canvas::new(SIZE.width, SIZE.height),
            now: Instant::now(),
            listed,
        };
        picker.settle();
        picker
    }

    fn session(&self) -> &PickerSession {
        self.runtime.app().daemon.windows.values().next().unwrap()
    }

    /// 后台交回来一件事。
    fn tell(&mut self, message: SessionMessage) {
        let handle = self.runtime.app().handle.clone();
        handle.expect("窗口开着就有句柄").update(move |shell| {
            let portal = *shell.daemon.windows.keys().next().unwrap();
            shell.session_message(portal, message);
        });
        self.runtime.woken();
    }

    fn chosen(&self) -> Vec<String> {
        let paths = self.session().selected_paths();
        let names = paths.iter().map(|path| path.file_name().unwrap());
        names
            .map(|name| name.to_string_lossy().into_owned())
            .collect()
    }

    fn frame(&mut self) {
        let context = FrameContext {
            now: self.now,
            previous_frame: Duration::ZERO,
        };
        self.runtime
            .paint(WINDOW, context, &mut self.canvas, &mut Damage::default());
        tondo_ui::readable::check_readable(self.runtime.accessibility_tree(WINDOW));
        self.now += Duration::from_millis(16);
    }

    fn settle(&mut self) {
        for _ in 0..40 {
            self.frame();
        }
    }

    /// 等后台的做完、收下（文件夹读好，交来的都改上）。
    fn wait(&mut self) {
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(5));
            self.runtime.woken();
            self.settle();
        }
    }

    fn input(&mut self, event: InputEvent) {
        self.runtime.input(WINDOW, event, &mut Default::default());
    }

    /// 按了一下，还没画。
    fn press(&mut self, modifiers: Modifiers, key: Key) {
        let text = None;
        self.input(InputEvent::Key(KeyInput {
            key,
            text,
            modifiers,
        }));
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.press(modifiers, key);
        self.settle();
    }

    fn type_letter(&mut self, modifiers: Modifiers, letter: &str) {
        let (key, text) = (Key::Other, Some(letter.to_owned()));
        self.input(InputEvent::Key(KeyInput {
            key,
            text,
            modifiers,
        }));
    }

    fn click(&mut self, (x, y): (f64, f64)) {
        let button = PointerButton::Primary;
        self.input(InputEvent::PointerMoved { x, y });
        self.input(InputEvent::PointerPressed { x, y, button });
        self.input(InputEvent::PointerReleased { x, y, button });
        self.settle();
    }
}

fn numbered(count: usize) -> Vec<String> {
    (0..count).map(|index| format!("f{index:06}.txt")).collect()
}

const MANY: PickerKind = PickerKind::OpenFile {
    multiple: true,
    directory: false,
};

/// Shift 一直从最先那一个起，按几下、换个方向都是。
#[test]
fn shift_keeps_reaching_from_where_it_started() {
    for view in [PickerViewMode::List, PickerViewMode::Columns] {
        let mut picker = Picker::showing(MANY, view, &numbered(9));
        picker.click((400.0, 200.0));
        let [first] = &picker.chosen()[..] else {
            panic!("点了一个")
        };
        let first: usize = first[1..7].parse().unwrap();
        for _ in 0..3 {
            picker.key(SHIFT, Key::Down);
        }
        let reached = |from, to| numbered(9)[from..=to].to_vec();
        assert_eq!(picker.chosen(), reached(first, first + 3));
        for _ in 0..4 {
            picker.key(SHIFT, Key::Up);
        }
        assert_eq!(picker.chosen(), reached(first - 1, first));
    }
}

/// 真的建在盘上的一层层文件夹：`d00`…`d04`，每个里面 `e00`…`e04`，再里面一个 `x`。
fn nested_folders() -> (tempfile::TempDir, Vec<String>) {
    let root = tempfile::tempdir().expect("create root");
    for outer in 0..5 {
        for inner in 0..5 {
            let folder = root.path().join(format!("d{outer:02}/e{inner:02}/x"));
            std::fs::create_dir_all(folder).expect("create folder");
        }
    }
    let names = (0..5).map(|index| format!("d{index:02}/")).collect();
    (root, names)
}

/// 分栏里上下键一直在这一栏里走，经过的文件夹在右边打开给人看；→ 走进去，← 走出来。
#[test]
fn arrows_walk_down_a_column_of_folders_without_falling_into_them() {
    let (root, names) = nested_folders();
    let folder = root.path().to_path_buf();
    let pick_folder = PickerKind::OpenFile {
        multiple: false,
        directory: true,
    };
    for kind in [MANY, pick_folder] {
        let mut picker = Picker::showing_in(folder.clone(), kind, PickerViewMode::Columns, &names);
        let mut walk = |key, shown: &str, lane, row| {
            picker.key(Modifiers::default(), key);
            picker.wait();
            let session = picker.session();
            let deepest = session.columns_chain().last().unwrap();
            assert_eq!(deepest, &folder.join(shown), "{key:?}");
            assert_eq!(session.columns_focused(), lane, "{key:?}");
            assert_eq!(session.chosen().cursor(), Some(row), "{key:?}");
        };
        walk(Key::Down, "d00", 0, 0);
        walk(Key::Down, "d01", 0, 1);
        walk(Key::Down, "d02", 0, 2);
        walk(Key::Up, "d01", 0, 1);
        walk(Key::End, "d04", 0, 4);
        walk(Key::Right, "d04", 1, 0);
        walk(Key::Down, "d04/e01", 1, 1);
        walk(Key::Right, "d04/e01", 2, 0);
        walk(Key::Left, "d04/e01", 1, 1);
        walk(Key::Left, "d04/e01", 0, 4);
        walk(Key::Up, "d03", 0, 3);
    }
}

/// 点开一个文件夹再按 ←：回到它所在的那一栏，不是往右再开一栏。
#[test]
fn left_after_clicking_a_folder_goes_back_to_its_column() {
    let (root, names) = nested_folders();
    let folder = root.path().to_path_buf();
    let mut picker = Picker::showing_in(folder, MANY, PickerViewMode::Columns, &names);
    picker.click((300.0, 140.0));
    picker.wait();
    assert_eq!(picker.session().columns_focused(), 1, "点开的走进去");
    let opened = picker.session().columns_chain().to_vec();

    picker.key(Modifiers::default(), Key::Left);
    picker.wait();

    assert_eq!(picker.session().columns_focused(), 0);
    assert_eq!(picker.session().columns_chain(), opened);
    assert!(picker.session().chosen().cursor().is_some());
}

/// 右键菜单对着右边那一栏里的一项，菜单还没画出来就接着按键走到别处：那一栏换了，菜单不再对着谁，更不能崩。
#[test]
fn walking_on_right_after_a_right_click_is_safe() {
    let (root, names) = nested_folders();
    let folder = root.path().to_path_buf();
    let mut picker = Picker::showing_in(folder, MANY, PickerViewMode::Columns, &names);
    picker.key(Modifiers::default(), Key::Down);
    picker.wait();
    for key in [Key::Down, Key::Up, Key::Right, Key::Left] {
        let (x, y, button) = (600.0, 100.0, PointerButton::Secondary);
        picker.input(InputEvent::PointerMoved { x, y });
        picker.input(InputEvent::PointerPressed { x, y, button });
        picker.input(InputEvent::PointerReleased { x, y, button });
        assert!(picker.session().unselected_menu_target(Some(1)).is_some());
        picker.press(Modifiers::default(), key);
        picker.wait();
        if !picker.runtime.popups(WINDOW).is_empty() {
            picker.key(Modifiers::default(), Key::Escape);
        }
    }
}

/// 读不了的文件夹，那一栏写上原因，不是空着一片。
#[test]
fn a_column_that_cannot_be_read_says_why() {
    let (root, names) = nested_folders();
    let folder = root.path().to_path_buf();
    std::fs::remove_dir_all(folder.join("d00")).unwrap();
    let mut picker = Picker::showing_in(folder, MANY, PickerViewMode::Columns, &names);
    picker.key(Modifiers::default(), Key::Down);
    picker.wait();
    assert!(matches!(
        picker.session().column_source(1),
        crate::picker_session::DirectoryListing::Failed(_)
    ));
}

/// 名字框里能写路径，文件夹是中文的也照样画得出来；再点进来选中的是最后那一段的主名。
#[test]
fn a_path_can_be_typed_into_the_save_name() {
    let kind = PickerKind::SaveFile {
        default_name: Some("报告.pdf".to_owned()),
    };
    let mut picker = Picker::showing(kind, PickerViewMode::List, &numbered(3));
    for letter in "照片/1.png".chars() {
        picker.type_letter(Modifiers::default(), &letter.to_string());
        picker.settle();
    }
    // 打开时选着主名，打的字换掉它，扩展名留着。
    assert_eq!(picker.session().name_input(), "照片/1.png.pdf");
}

/// 分栏里几栏列表都想要键盘焦点：点进名字框、搜索框，按 Ctrl+L、Ctrl+Shift+N 打开的框，打的字都进框里，不被列表拿走。
#[test]
fn fields_take_the_typing_in_columns_too() {
    let save = || PickerKind::SaveFile {
        default_name: Some("报告.pdf".to_owned()),
    };
    let in_columns = |kind| Picker::showing(kind, PickerViewMode::Columns, &numbered(3));
    let type_word = |picker: &mut Picker| {
        for letter in ["新", "的"] {
            picker.type_letter(Modifiers::default(), letter);
            picker.settle();
        }
    };

    let mut picker = in_columns(save());
    type_word(&mut picker);
    assert_eq!(
        picker.session().name_input(),
        "新的.pdf",
        "一打开就能打名字"
    );

    let mut picker = in_columns(save());
    picker.click((600.0, 300.0));
    picker.click((600.0, f64::from(SIZE.height) - 30.0));
    type_word(&mut picker);
    assert!(picker.session().name_input().contains("新的"), "点进名字框");

    let mut picker = in_columns(MANY);
    picker.type_letter(CTRL, "f");
    picker.wait();
    type_word(&mut picker);
    assert_eq!(picker.session().search_input(), "新的");

    let mut picker = in_columns(MANY);
    picker.type_letter(CTRL, "l");
    picker.wait();
    type_word(&mut picker);
    let draft = |picker: &Picker| picker.session().address_editing().unwrap().draft.clone();
    assert_eq!(draft(&picker), "新的", "Ctrl+L 全选着，打的字换掉地址");
}

/// 地址框一打开就全选着，打的字、粘贴的路径换掉它；改到一半再按一次又全选上。
#[test]
fn ctrl_l_selects_the_whole_address_every_time() {
    let mut picker = Picker::showing(MANY, PickerViewMode::List, &numbered(3));
    let draft = |picker: &Picker| picker.session().address_editing().unwrap().draft.clone();
    for letter in ["甲", "乙"] {
        picker.type_letter(CTRL, "l");
        picker.wait();
        picker.type_letter(Modifiers::default(), letter);
        picker.wait();
        assert_eq!(draft(&picker), letter);
    }
}

/// 十万个文件里做一下不比五百个里慢出一帧（主窗口的在 `app-ui` 的 `scaling_tests.rs`）。只有优化构建的耗时有意义：
/// `cargo test --profile fast -p portal-backend --lib one_operation_fits -- --ignored --nocapture`
#[test]
#[ignore = "量耗时，单独跑"]
fn one_operation_fits_in_a_frame() {
    type Step = fn(&mut Picker, usize);
    fn nothing(_: &mut Picker, _: usize) {}
    fn point(picker: &mut Picker, round: usize) {
        let y = 200.0 + (round % 5) as f64 * 40.0;
        picker.input(InputEvent::PointerMoved { x: 400.0, y });
    }
    fn press_row(picker: &mut Picker, round: usize) {
        picker.click((400.0, 200.0 + (round % 5) as f64 * 40.0));
    }
    fn choose_all(picker: &mut Picker, _: usize) {
        picker.type_letter(CTRL, "a");
        picker.settle();
    }
    fn scroll(picker: &mut Picker, round: usize) {
        picker.input(InputEvent::Scroll {
            x: 400.0,
            y: 400.0,
            axis: Axis::Vertical,
            delta: ScrollDelta::Steps(if round.is_multiple_of(2) { 3.0 } else { -3.0 }),
        });
    }
    let operations: [(&str, Step, Step); 14] = [
        ("悬停", nothing, point),
        ("点一下", point, |picker, round| {
            let (x, y) = (400.0, 200.0 + (round % 5) as f64 * 40.0);
            let button = PointerButton::Primary;
            picker.input(InputEvent::PointerPressed { x, y, button });
            picker.input(InputEvent::PointerReleased { x, y, button });
        }),
        ("滚一下", press_row, scroll),
        ("下", press_row, |picker, _| {
            picker.press(Modifiers::default(), Key::Down)
        }),
        ("Shift+下", choose_all, |picker, _| {
            picker.press(SHIFT, Key::Down)
        }),
        ("Shift+End", press_row, |picker, _| {
            picker.press(SHIFT, Key::End)
        }),
        ("全选", press_row, |picker, _| {
            picker.type_letter(CTRL, "a")
        }),
        ("全选着悬停", choose_all, point),
        ("全选着滚", choose_all, scroll),
        (
            "全选着右键",
            |picker, round| {
                // 菜单开着才按：没开时 Esc 是关窗口。
                if !picker.runtime.popups(WINDOW).is_empty() {
                    picker.key(Modifiers::default(), Key::Escape);
                }
                choose_all(picker, round);
            },
            |picker, _| {
                let (x, y, button) = (400.0, 240.0, PointerButton::Secondary);
                picker.input(InputEvent::PointerPressed { x, y, button });
                picker.input(InputEvent::PointerReleased { x, y, button });
            },
        ),
        (
            "打字跳",
            |picker, round| {
                if !picker.runtime.popups(WINDOW).is_empty() {
                    picker.key(Modifiers::default(), Key::Escape);
                }
                press_row(picker, round);
            },
            |picker, _| picker.type_letter(Modifiers::default(), "f"),
        ),
        ("读好了", nothing, |picker, _| {
            let listed = picker.listed.clone();
            picker.tell(SessionMessage::ScanReady(Box::new(listed)));
        }),
        ("点列头", nothing, |picker, _| {
            let column = crate::picker_session::ListColumn::Name;
            picker.tell(SessionMessage::SortColumnClicked { column });
        }),
        ("换视图来回", nothing, |picker, _| {
            let view = picker.session().chosen_view_mode();
            for mode in [PickerViewMode::List, PickerViewMode::Icons, view] {
                picker.tell(SessionMessage::ViewModeSelected { mode });
            }
        }),
    ];
    for view in [
        PickerViewMode::List,
        PickerViewMode::Icons,
        PickerViewMode::Columns,
    ] {
        let mut pickers = [500, 100_000].map(|count| Picker::showing(MANY, view, &numbered(count)));
        for (name, prepare, step) in operations {
            let [few, many] = pickers.each_mut().map(|picker| {
                let mut taken: Vec<[Duration; 2]> = (0..5)
                    .map(|round| {
                        prepare(picker, round);
                        picker.settle();
                        let started = Instant::now();
                        step(picker, round);
                        let handled = started.elapsed();
                        picker.frame();
                        let drawn = started.elapsed() - handled;
                        picker.settle();
                        [handled, drawn]
                    })
                    .collect();
                taken.sort();
                taken[2].map(|time| time.as_secs_f64() * 1000.0)
            });
            let slow = many[0] > 4.0 || many[1] - few[1] > 4.0;
            println!(
                "{view:?} {name}：处理 {:.2} → {:.2} 毫秒，画 {:.2} → {:.2} 毫秒{}",
                few[0],
                many[0],
                few[1],
                many[1],
                if slow { "  慢" } else { "" }
            );
        }
    }
}

/// 主程序里关了「动画」，选择窗也不动。
#[test]
fn the_chooser_stands_still_when_animations_are_switched_off() {
    let mut picker = Picker::showing(MANY, PickerViewMode::List, &[]);
    assert!(!tondo::reduced_motion());
    let handle = picker.runtime.app().handle.clone();
    handle
        .expect("窗口开着就有句柄")
        .update(|shell| shell.daemon.look.animations = false);
    picker.wait();
    assert!(tondo::reduced_motion());
}
