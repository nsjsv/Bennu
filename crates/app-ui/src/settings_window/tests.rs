//! 设置窗口：不开窗口，按快照画出来、点一点，看发回主窗口的消息。

use std::sync::{Arc, Mutex};

use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use tondo::accesskit::Role;
use tondo::{
    Application, Canvas, Damage, FrameContext, InputEvent, Key, KeyInput, Modifiers, PointerButton,
    Size, WindowRequests, WindowState, MAIN_WINDOW,
};

use super::app::Placement;
use super::app::SettingsApp;
use super::{Link, SettingsSnapshot, SettingsWindow};
use crate::actions::editor::{ActionEditor, ActionTemplate};
use crate::actions::RunValues;
use crate::app::transfer::TransferMessage;
use crate::app::FileBrowser;
use crate::model::{
    ContextMenuSettingsPage, Message, SettingsCategory, SettingsSubpage, WindowControlKind,
    WindowControlSide,
};
use crate::shortcuts::{CaptureSlot, KeyPress, ShortcutAction, ShortcutCaptureState};
use bennu_state::StoredWindowSize;

const WIDTH: u32 = 900;
const HEIGHT: u32 = 680;

fn runtime(
    snapshot: SettingsSnapshot,
    (width, height): (u32, u32),
) -> (
    tondo_ui::Runtime<SettingsApp>,
    mpsc::UnboundedReceiver<Message>,
) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let app = SettingsApp::new(
        snapshot,
        sender,
        Arc::new(Mutex::new(Link::default())),
        Placement {
            parent: None,
            size: (WIDTH, HEIGHT),
        },
    );
    let mut runtime = tondo_ui::Runtime::new(app);
    runtime.configure(MAIN_WINDOW, Size { width, height }, 1.0);
    (runtime, receiver)
}

/// 调样子用：把设置窗口深浅两套各画一张，铺在一块带颜色的底上（像合成器模糊后的桌面），存到 `TONDO_SHOTS`
/// 指的目录（默认 /tmp/tondo-shots）。默认不跑：`cargo test -p app-ui settings_shots -- --ignored`。
#[test]
#[ignore = "调样子时手动跑"]
fn settings_shots() {
    let dir = std::env::var_os("TONDO_SHOTS")
        .map_or_else(|| std::path::PathBuf::from("/tmp/tondo-shots"), Into::into);
    std::fs::create_dir_all(&dir).expect("建得了目录");
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    // 启动时才填的输入框，照启动那样填上。
    browser.transfer_device_alias_input = browser.effective_transfer_device_alias();
    browser.transfer_port_input = browser.user_config().transfer_port.to_string();
    browser.transfer_download_dir_input = browser.configured_transfer_download_dir();
    let editor = SettingsSubpage::ActionEditor(Box::new(ActionEditor::from_template(
        ActionTemplate::ALL[0],
        browser.action_library.types(),
        RunValues::starting_now(),
    )));
    // 长的页画高一点看全。
    let pages = [
        (SettingsCategory::General, None, "general", HEIGHT),
        (SettingsCategory::Appearance, None, "appearance", 1500),
        (SettingsCategory::View, None, "view", HEIGHT),
        (SettingsCategory::Preview, None, "preview", 1000),
        (SettingsCategory::ContextMenu, None, "context-menus", 1000),
        (SettingsCategory::Shortcuts, None, "shortcuts", 3600),
        (SettingsCategory::Actions, None, "actions", 1000),
        (
            SettingsCategory::Actions,
            Some(editor),
            "action-editor",
            1400,
        ),
        (SettingsCategory::Search, None, "search", HEIGHT),
        (SettingsCategory::Index, None, "index", 1100),
        (SettingsCategory::Transfer, None, "transfer", 1000),
        (SettingsCategory::About, None, "about", HEIGHT),
        (
            SettingsCategory::About,
            Some(SettingsSubpage::Logs),
            "logs",
            HEIGHT,
        ),
    ];
    for (category, subpage, name, height) in pages {
        browser.selected_settings_category = category;
        browser.settings_subpage = subpage;
        for dark in [true, false] {
            let mut snapshot = SettingsSnapshot::of(&browser);
            snapshot.dark = dark;
            let (mut runtime, _) = runtime(snapshot, (WIDTH, height));
            let mut canvas = Canvas::new(WIDTH, height);
            paint_until_still(&mut runtime, &mut canvas);
            let shade = if dark { "dark" } else { "light" };
            save(&canvas, &dir.join(format!("settings-{name}-{shade}.png")));
        }
    }
}

/// 测试里开着的设置窗口：按快照画好，发输入，看送回主窗口的消息。
struct Opened {
    runtime: tondo_ui::Runtime<SettingsApp>,
    messages: mpsc::UnboundedReceiver<Message>,
    canvas: Canvas,
}

impl Opened {
    fn of(browser: &FileBrowser) -> Self {
        let (runtime, messages) = runtime(SettingsSnapshot::of(browser), (WIDTH, HEIGHT));
        let mut opened = Self {
            runtime,
            messages,
            canvas: Canvas::new(WIDTH, HEIGHT),
        };
        opened.settle();
        // 一开始的大小（窗口管理器头一回给的）不是测试要看的。
        opened.sent();
        opened
    }

    fn settle(&mut self) {
        paint_until_still(&mut self.runtime, &mut self.canvas);
    }

    fn send(&mut self, event: InputEvent) {
        self.runtime
            .input(MAIN_WINDOW, event, &mut WindowRequests::default());
        self.settle();
    }

    fn press(&mut self, (x, y): (f64, f64)) {
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Primary,
        });
    }

    fn release(&mut self, (x, y): (f64, f64)) {
        self.send(InputEvent::PointerReleased {
            x,
            y,
            button: PointerButton::Primary,
        });
    }

    fn click(&mut self, spot: (f64, f64)) {
        self.press(spot);
        self.release(spot);
    }

    fn key(&mut self, key: Key, text: Option<&str>, modifiers: Modifiers) {
        self.send(InputEvent::Key(KeyInput {
            key,
            text: text.map(str::to_owned),
            modifiers,
        }));
    }

    /// 读屏软件那边这种角色的控件，从上到下、从左到右，各自的中心。
    fn spots(&mut self, role: Role) -> Vec<(f64, f64)> {
        let tree = self.runtime.accessibility_tree(MAIN_WINDOW);
        let mut spots: Vec<(f64, f64)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == role)
            .filter_map(|(_, node)| node.bounds())
            .map(|rect| ((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0))
            .collect();
        spots.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)));
        spots
    }

    /// 写着 `words` 的那段字（分类栏里的一项）的中心。
    fn words(&mut self, words: &str) -> (f64, f64) {
        let tree = self.runtime.accessibility_tree(MAIN_WINDOW);
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(words))
            .and_then(|(_, node)| node.bounds())
            .map(|rect| ((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0))
            .unwrap_or_else(|| panic!("窗口里有「{words}」"))
    }

    fn sent(&mut self) -> Vec<Message> {
        std::iter::from_fn(|| self.messages.try_recv().ok()).collect()
    }
}

fn browser_on(category: SettingsCategory) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.selected_settings_category = category;
    browser
}

#[test]
fn controls_send_the_main_window_its_own_messages() {
    let browser = browser_on(SettingsCategory::View);
    let mut window = Opened::of(&browser);
    let switches = window.spots(Role::Switch);
    window.click(switches[0]);
    let sent = window.sent();
    assert!(
        matches!(sent.as_slice(), [Message::ShowHiddenFilesToggled]),
        "{sent:?}"
    );
    let general = window.words("General");
    window.click(general);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SettingsCategorySelected(SettingsCategory::General)]
    ));
}

/// 组里相邻两项中间一条线：组标题下面、最后一项下面、只有一项的组里都没有。屏幕放大 1.25 倍、界面字号
/// 再放大一点时，线还是整一个像素厚，不是糊的一条灰带。
#[test]
fn neighbouring_rows_in_a_group_are_split_by_one_crisp_line() {
    // 「文件显示」两个开关、「多栏视图」两个下拉框、「鼠标」一个下拉框。
    let browser = browser_on(SettingsCategory::View);
    let mut window = Opened::of(&browser);
    let lines = window.runtime.bounds_of::<tondo_ui::Rule>(MAIN_WINDOW);
    let switches = window.spots(Role::Switch);
    assert_eq!(lines.len(), 2, "{lines:?}");
    let middle = f64::from(lines[0].y) + f64::from(lines[0].height) / 2.0;
    assert!(
        switches[0].1 < middle && middle < switches[1].1,
        "{lines:?} {switches:?}"
    );
    let mut snapshot = SettingsSnapshot::of(&browser);
    snapshot.zoom = 1.1;
    let (mut runtime, _) = runtime(snapshot, (WIDTH, HEIGHT));
    let size = Size {
        width: WIDTH,
        height: HEIGHT,
    };
    runtime.configure(MAIN_WINDOW, size, 1.25);
    paint_until_still(&mut runtime, &mut Canvas::new(WIDTH, HEIGHT));
    let lines = runtime.bounds_of::<tondo_ui::Rule>(MAIN_WINDOW);
    assert!(
        lines.len() == 2 && lines.iter().all(|line| line.height == 1),
        "{lines:?}"
    );
}

#[test]
fn escape_asks_the_main_window_to_back_out() {
    let mut window = Opened::of(&browser_on(SettingsCategory::About));
    window.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SettingsWindowEscape]
    ));
}

#[test]
fn recording_a_shortcut_takes_the_keys_and_escape_cancels_it() {
    let mut browser = browser_on(SettingsCategory::Shortcuts);
    browser.shortcut_capture = Some(ShortcutCaptureState::new(
        ShortcutAction::NewTab.into(),
        CaptureSlot::Add,
    ));
    let mut window = Opened::of(&browser);
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    // 单按修饰键是组合键的开头，不算一下。
    window.key(Key::Modifier, None, ctrl);
    window.key(Key::Other, Some("u"), ctrl);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::ShortcutKeyRecorded(Some(press))] if *press == KeyPress::ctrl('U')
        ),
        "{sent:?}"
    );
    // 回车、Tab 也是录的键，不点按钮、不换焦点。
    window.key(Key::Tab, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::ShortcutKeyRecorded(Some(_))]
    ));
    // 录键时的 Esc 是取消录键，不是关窗口。
    window.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::ShortcutCaptureCanceled]
    ));
}

#[test]
fn dragging_a_menu_item_moves_it_at_once_and_tells_the_main_window() {
    let browser = browser_on(SettingsCategory::ContextMenu);
    let mut window = Opened::of(&browser);
    let open = window.words("Open");
    let below = window.words("Smart Extract Here");
    window.press(open);
    // 拖过第三项的中线。
    let target = (open.0, below.1 + 6.0);
    window.send(InputEvent::PointerMoved {
        x: target.0,
        y: (open.1 + target.1) / 2.0,
    });
    window.send(InputEvent::PointerMoved {
        x: target.0,
        y: target.1,
    });
    window.release(target);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::ContextMenuSettingsItemMoved {
                page: ContextMenuSettingsPage::FileEntry,
                from: 0,
                to: 2,
            }]
        ),
        "{sent:?}"
    );
    // 不等主窗口交回新快照，第三个位置上已经是它。
    assert_eq!(window.words("Open").1.round(), below.1.round());
}

#[test]
fn dragging_a_window_button_past_the_middle_sends_it_to_the_other_side() {
    let mut window = Opened::of(&browser_on(SettingsCategory::Appearance));
    let bar = |window: &Opened| {
        window
            .runtime
            .bounds_of::<tondo_ui::ReorderBar<SettingsApp>>(MAIN_WINDOW)[0]
    };
    // 标题栏预览在页的下半截：滚到它露出来。
    while bar(&window).y + bar(&window).height > HEIGHT as i32 - 40 {
        window.send(InputEvent::Scroll {
            x: f64::from(WIDTH) / 2.0,
            y: f64::from(HEIGHT) / 2.0,
            axis: tondo::Axis::Vertical,
            delta: tondo::ScrollDelta::Steps(1.0),
        });
    }
    let shown = bar(&window);
    let middle = f64::from(shown.y) + f64::from(shown.height) / 2.0;
    // 关闭是右头最后一个（24 宽的圆）：拖到左半边。
    let close = (f64::from(shown.x + shown.width) - 12.0, middle);
    let target = (f64::from(shown.x) + 40.0, middle);
    window.press(close);
    window.send(InputEvent::PointerMoved {
        x: (close.0 + target.0) / 2.0,
        y: middle,
    });
    window.send(InputEvent::PointerMoved {
        x: target.0,
        y: middle,
    });
    window.release(target);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::WindowControlPlaced {
                kind: WindowControlKind::Close,
                side: WindowControlSide::Left,
                before: None,
            }]
        ),
        "{sent:?}"
    );
}

#[test]
fn with_close_on_the_left_the_settings_window_closes_from_its_top_left_corner() {
    let corner = (30.0, 28.0);
    let mut window = Opened::of(&browser_on(SettingsCategory::About));
    window.click(corner);
    assert!(window.sent().is_empty(), "关闭在右边时左上角是窗口的名字");
    let mut config = crate::config::default_user_config();
    config
        .window_controls
        .place(WindowControlKind::Close, WindowControlSide::Left, None);
    let (browser, _) = FileBrowser::new(config);
    let mut window = Opened::of(&browser);
    window.click(corner);
    let sent = window.sent();
    assert!(
        matches!(sent.as_slice(), [Message::SettingsWindowClosed]),
        "{sent:?}"
    );
}

#[test]
fn typing_in_a_field_keeps_the_draft_and_reports_each_change() {
    let mut browser = browser_on(SettingsCategory::Transfer);
    browser.transfer_port_input = "53317".to_owned();
    let mut window = Opened::of(&browser);
    let fields = window.spots(Role::TextInput);
    // 端口的框是第一个（PIN 没开）。
    window.click(fields[0]);
    window.key(Key::End, None, Modifiers::default());
    window.key(Key::Other, Some("8"), Modifiers::default());
    window.key(Key::Other, Some("9"), Modifiers::default());
    let changes: Vec<String> = window
        .sent()
        .into_iter()
        .filter_map(|message| match message {
            Message::Transfer(TransferMessage::PortInputChanged(value)) => Some(value),
            _ => None,
        })
        .collect();
    // 主窗口那边还没交回新快照：第二下接着自己的草稿打，不拿旧值拼。
    assert_eq!(changes, ["533178", "5331789"]);
}

#[test]
fn a_field_changed_but_not_entered_has_a_confirm_button_beside_it() {
    let mut browser = browser_on(SettingsCategory::Transfer);
    browser.transfer_port_input = "53317".to_owned();
    let mut clean = Opened::of(&browser);
    browser.transfer_port_input = "53318".to_owned();
    let mut changed = Opened::of(&browser);
    // 没改的连收起来的「确定」都不在（Tab、读屏软件落不到它上面）；改过的框给它让出地方。
    assert_eq!(
        changed.spots(Role::Button).len(),
        clean.spots(Role::Button).len() + 1
    );
    let (wide, narrow) = (
        clean.spots(Role::TextInput)[0],
        changed.spots(Role::TextInput)[0],
    );
    assert!(narrow.0 < wide.0, "{wide:?} {narrow:?}");
}

#[test]
fn only_a_size_the_user_dragged_is_reported() {
    let mut window = Opened::of(&browser_on(SettingsCategory::About));
    let size = |width, height| Size { width, height };
    window.runtime.configure(MAIN_WINDOW, size(1250, 900), 1.25);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::SettingsWindowResized((1000, 720))]
        ),
        "{sent:?}"
    );
    // 平铺着时大小是布局定的：不算。
    window.send(InputEvent::WindowState(WindowState {
        tiled: true,
        ..WindowState::default()
    }));
    window
        .runtime
        .configure(MAIN_WINDOW, size(2000, 1400), 1.25);
    assert!(window.sent().is_empty());
}

#[test]
fn the_size_is_remembered_per_screen_and_only_after_a_drag() {
    let laptop = StoredWindowSize {
        screen: (2048, 1152),
        size: (1000, 720),
    };
    // 界面字号 14：主窗口量到的屏幕是放大后的单位，按不放大的认。
    let zoom = 14.0 / 13.0;
    let measured = Some((2048.0 / zoom, 1152.0 / zoom));
    assert_eq!(
        super::opening_size(zoom, measured, &[laptop]),
        (Some((2048, 1152)), (1000, 720))
    );
    let elsewhere = Some((3840.0 / zoom, 2160.0 / zoom));
    assert_eq!(
        super::opening_size(zoom, elsewhere, &[laptop]).1,
        (744, 640),
        "别的屏幕上没记过：默认大小"
    );

    let mut window = SettingsWindow::detached();
    window.screen = Some((2048, 1152));
    window.opened_at = (1000, 720);
    assert_eq!(window.size_to_remember(), None);
    window.resized((1000, 720));
    assert_eq!(window.size_to_remember(), None, "没变不记");
    window.resized((1100, 760));
    assert_eq!(
        window.size_to_remember(),
        Some(StoredWindowSize {
            size: (1100, 760),
            ..laptop
        })
    );
}

/// 配色卡片铺满整行：两头和上下各行的悬停底对齐，左右空得一样（差不过一个像素）；默认大小和拖宽了都是一排
/// 四张，窄到放不下才少排几张。各种缩放下都这样。
#[test]
fn color_schemes_span_the_rows_evenly_at_any_width() {
    let (default_width, height) = super::app::initial_size(None, None);
    for (width, per_line) in [(default_width, 4), (1000, 4), (640, 3)] {
        for scale in [1.0, 1.25, 1.5, 2.0, 1.25 * 14.0 / 13.0] {
            let mut window = Opened::of(&browser_on(SettingsCategory::Appearance));
            let physical = |logical: u32| (f64::from(logical) * scale).round() as u32;
            window.runtime.configure(
                MAIN_WINDOW,
                Size {
                    width: physical(width),
                    height: physical(height),
                },
                scale,
            );
            window.settle();
            let cards = window
                .runtime
                .bounds_of::<tondo_ui::OptionCard<SettingsApp>>(MAIN_WINDOW);
            let line: Vec<_> = cards.iter().filter(|card| card.y == cards[0].y).collect();
            let rule = window.runtime.bounds_of::<tondo_ui::Rule>(MAIN_WINDOW)[0];
            let (first, last) = (line[0], line[line.len() - 1]);
            let (left, right) = (rule.x - first.x, last.right() - rule.right());
            let at = format!("{width} 宽、放大 {scale}：{line:?} {rule:?}");
            assert_eq!(line.len(), per_line, "{at}");
            assert!(left > 0 && (left - right).abs() <= 1, "{at}");
        }
    }
}

/// 预乘过的颜色盖在一块从蓝到橙的底上（像合成器模糊后的桌面），存成图片。
fn save(canvas: &Canvas, path: &std::path::Path) {
    let (width, height) = (canvas.width(), canvas.height());
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let [r, g, b, a] = canvas.rgba_at(x, y);
            let behind = [
                40 + (180 * x / width) as u8,
                90,
                200 - (150 * y / height) as u8,
            ];
            let keep = 255 - u32::from(a);
            for (channel, under) in [r, g, b].into_iter().zip(behind) {
                rgb.push((u32::from(channel) + u32::from(under) * keep / 255) as u8);
            }
        }
    }
    image::save_buffer(path, &rgb, width, height, image::ColorType::Rgb8).expect("写得了图片");
}

/// 像平台那样一帧帧画，直到不再要帧（出现的动画走完）。
fn paint_until_still(runtime: &mut tondo_ui::Runtime<SettingsApp>, canvas: &mut Canvas) {
    let mut now = Instant::now();
    for _ in 0..240 {
        let mut damage = Damage::default();
        runtime.paint(
            MAIN_WINDOW,
            FrameContext {
                now,
                previous_frame: Duration::ZERO,
            },
            canvas,
            &mut damage,
        );
        now += Duration::from_micros(16_667);
        if !runtime.wants_frame(MAIN_WINDOW) {
            return;
        }
    }
}

#[test]
fn dragging_a_step_moves_it_at_once_and_tells_the_main_window() {
    let mut browser = browser_on(SettingsCategory::Actions);
    let mut editor = ActionEditor::from_template(
        ActionTemplate::ALL[0],
        browser.action_library.types(),
        RunValues::starting_now(),
    );
    editor.draft.steps = vec![
        crate::actions::editor::StepDraft::CopyPaths,
        crate::actions::editor::StepDraft::Trash(crate::actions::TrashScope::Selected),
    ];
    browser.settings_subpage = Some(SettingsSubpage::ActionEditor(Box::new(editor)));
    let mut window = Opened::of(&browser);
    let first = window.words("Step 1");
    let second = window.words("Step 2");
    window.press(first);
    window.send(InputEvent::PointerMoved {
        x: first.0,
        y: (first.1 + second.1) / 2.0,
    });
    let target = (first.0, second.1 + 30.0);
    window.send(InputEvent::PointerMoved {
        x: target.0,
        y: target.1,
    });
    window.release(target);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::Action(crate::app::actions::ActionMessage::Editor(
                crate::app::actions::EditorMessage::Edit(
                    crate::actions::editor::DraftEdit::StepMoved { from: 0, to: 1 }
                )
            ))]
        ),
        "{sent:?}"
    );
    // 不等主窗口交回新快照，删除那一步已经在上面（「第几步」按位置，种类跟着那一步走）。
    let tree = window.runtime.accessibility_tree(MAIN_WINDOW);
    let mut kinds: Vec<(f64, String)> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ComboBox)
        .filter_map(|(_, node)| Some((node.bounds()?.y0, node.value()?.to_owned())))
        .collect();
    kinds.sort_by(|a, b| a.0.total_cmp(&b.0));
    let kinds: Vec<&str> = kinds.iter().map(|(_, kind)| kind.as_str()).collect();
    let trash = kinds.iter().position(|kind| *kind == "Move to Trash");
    let copy = kinds.iter().position(|kind| *kind == "Copy Path");
    assert!(trash < copy && trash.is_some(), "{kinds:?}");
}

#[test]
fn an_extension_tag_removes_itself() {
    let mut browser = browser_on(SettingsCategory::Preview);
    let documents = crate::config::PreviewFileSizeKind::ALL
        .iter()
        .position(|kind| *kind == crate::config::PreviewFileSizeKind::Document)
        .expect("有文档这一类");
    browser.preview_extension_expanded[documents] = true;
    let mut window = Opened::of(&browser);
    let remove = window.words("Remove pdf");
    window.click(remove);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::PreviewExtensionRemoved(index, extension)] if *index == documents && extension == "pdf"
        ),
        "{sent:?}"
    );
}

#[test]
fn a_reset_asks_first_and_the_dialog_answers_confirm_or_cancel() {
    let mut browser = browser_on(SettingsCategory::Preview);
    let documents = crate::config::PreviewFileSizeKind::ALL
        .iter()
        .position(|kind| *kind == crate::config::PreviewFileSizeKind::Document)
        .expect("有文档这一类");
    browser.preview_extension_expanded[documents] = true;
    let mut window = Opened::of(&browser);
    let reset = window.words("Reset");
    window.click(reset);
    let asked = crate::model::SettingsReset::PreviewExtensions(documents);
    assert!(
        matches!(window.sent().as_slice(), [Message::SettingsResetRequested(reset)] if *reset == asked)
    );
    // 主窗口记下了，确认框开着：Esc 取消，确认按钮确认。
    browser.settings_reset = Some(asked);
    let mut window = Opened::of(&browser);
    window.words("Restore Defaults?");
    window.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SettingsResetCanceled]
    ));
    let mut window = Opened::of(&browser);
    let confirm = window.words("Restore defaults");
    window.click(confirm);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SettingsResetConfirmed]
    ));
    // 强制重启也问一声，取消发它自己的取消。
    browser.settings_reset = None;
    browser.selected_settings_category = SettingsCategory::Index;
    browser.search_service.recovery =
        crate::model::SearchServiceRecoveryState::ConfirmingForceRestart;
    let mut window = Opened::of(&browser);
    window.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SearchServiceForceRestartCanceled]
    ));
}
