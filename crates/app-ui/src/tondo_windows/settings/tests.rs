//! 设置窗口：不开窗口，按快照画出来、点一点，看发回主窗口的消息。

use tondo::accesskit::Role;
use tondo::{Application, InputEvent, Key, Modifiers, WindowState};

mod about;
mod animations;
mod context_menus;
mod find;
mod tags;

use super::SettingsWindow;
use crate::actions::editor::{ActionEditor, ActionTemplate};
use crate::actions::RunValues;
use crate::app::transfer::{TransferMessage, VerifiedTransferDevice};
use crate::app::FileBrowser;
use crate::model::{
    ContextMenuSettingsPage, Message, SettingsCategory, SettingsSubpage, WindowControlKind,
    WindowControlSide,
};
use crate::shortcuts::{CaptureSlot, KeyPress, ShortcutAction, ShortcutCaptureState};
use crate::tondo_windows::app::{SideWindow, WindowsApp};
use crate::tondo_windows::test_window::{executor, save, shots_dir, Opened};
use crate::tondo_windows::WindowsSnapshot;
use bennu_state::StoredWindowSize;
use bennu_theme::window_controls::{SidebarStyle, WindowTransparency};

const WIDTH: u32 = 900;
const HEIGHT: u32 = 680;

/// 开着设置窗口的主窗口。
fn browser_with_settings(config: crate::config::UserConfig) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config);
    browser.settings_window = Some(SettingsWindow::open(1.0, None, &[]));
    browser
}

/// 主窗口开着设置窗口时交过去的那份快照。
fn snapshot_of(browser: &FileBrowser) -> WindowsSnapshot {
    WindowsSnapshot::of(browser).expect("设置窗口开着")
}

fn open(browser: &FileBrowser) -> Opened {
    open_at(snapshot_of(browser), (WIDTH, HEIGHT))
}

fn open_at(snapshot: WindowsSnapshot, size: (u32, u32)) -> Opened {
    Opened::of(snapshot, SideWindow::Settings, size)
}

/// 调样子用：把设置窗口深浅两套各画一张，铺在一块带颜色的底上（像合成器模糊后的桌面），存到 `TONDO_SHOTS`
/// 指的目录（默认 /tmp/tondo-shots）。默认不跑：`cargo test -p app-ui settings_shots -- --ignored`。
#[test]
#[ignore = "调样子时手动跑"]
fn settings_shots() {
    let dir = shots_dir();
    let mut config = crate::config::default_user_config();
    config.transfer_verified_devices = two_verified_phones();
    let mut browser = browser_with_settings(config);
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
            let mut snapshot = snapshot_of(&browser);
            snapshot.dark = dark;
            snapshot.theme = match dark {
                true => tondo_ui::Theme::dark(),
                false => tondo_ui::Theme::light(),
            };
            let window = open_at(snapshot, (WIDTH, height));
            let shade = if dark { "dark" } else { "light" };
            save(
                &window.canvas,
                &dir.join(format!("settings-{name}-{shade}.png")),
            );
        }
    }
}

fn browser_on(category: SettingsCategory) -> FileBrowser {
    let mut browser = browser_with_settings(crate::config::default_user_config());
    browser.selected_settings_category = category;
    browser
}

#[test]
fn controls_send_the_main_window_its_own_messages() {
    let browser = browser_on(SettingsCategory::View);
    let mut window = open(&browser);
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

/// 没试通显卡的机器上「显卡加速」没得选；试通了的点哪段换哪段，独立显卡那一项不受影响。
#[test]
fn how_much_to_use_the_gpu_can_only_be_chosen_where_the_gpu_works() {
    use crate::startup_rendering::StartupRenderingBackend;
    use bennu_tondo::GpuUse;
    for (backend, usable) in [
        (StartupRenderingBackend::Software, false),
        (StartupRenderingBackend::Vulkan, true),
    ] {
        let mut browser = browser_on(SettingsCategory::General);
        browser.start_rendering_with(backend);
        let mut window = open(&browser);
        let [discrete] = window.spots(Role::Switch)[..] else {
            panic!("通用页只有独立显卡那一个开关");
        };
        let choices = window.spots(Role::RadioButton);
        assert_eq!(choices.len(), if usable { 3 } else { 0 });
        if let [_smart, always, _off] = choices[..] {
            window.click(always);
            assert!(matches!(
                window.sent().as_slice(),
                [Message::GpuUseSelected(GpuUse::Always)]
            ));
        }
        window.click(discrete);
        assert!(matches!(
            window.sent().as_slice(),
            [Message::RenderingGpuPreferenceSelected(_)]
        ));
    }
}

/// 组里相邻两项中间一条线：组标题下面、最后一项下面、只有一项的组里都没有。屏幕放大 1.25 倍、界面字号
/// 再放大一点时，线还是整一个像素厚，不是糊的一条灰带。
#[test]
fn neighbouring_rows_in_a_group_are_split_by_one_crisp_line() {
    // 「没单独改过的文件夹」四个下拉框，「文件显示」两个开关，「多栏视图」两个下拉框，「鼠标」一个下拉框。
    let browser = browser_on(SettingsCategory::View);
    let mut window = open(&browser);
    let lines = window.runtime.bounds_of::<tondo_ui::Rule>(window.window);
    let switches = window.spots(Role::Switch);
    assert_eq!(lines.len(), 5, "{lines:?}");
    let middle = f64::from(lines[3].y) + f64::from(lines[3].height) / 2.0;
    assert!(
        switches[0].1 < middle && middle < switches[1].1,
        "{lines:?} {switches:?}"
    );
    let mut snapshot = snapshot_of(&browser);
    snapshot.zoom = 1.1;
    let mut window = open_at(snapshot, (WIDTH, HEIGHT));
    window.resize((WIDTH, HEIGHT), 1.25);
    let lines = window.runtime.bounds_of::<tondo_ui::Rule>(window.window);
    assert!(
        lines.len() == 5 && lines.iter().all(|line| line.height == 1),
        "{lines:?}"
    );
}

#[test]
fn escape_asks_the_main_window_to_back_out() {
    let mut window = open(&browser_on(SettingsCategory::About));
    window.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SideWindowKey(SideWindow::Settings, press)]
            if *press == KeyPress::named(crate::shortcuts::NamedKey::Escape)
    ));
}

#[test]
fn recording_a_shortcut_takes_the_keys_and_escape_cancels_it() {
    let mut browser = browser_on(SettingsCategory::Shortcuts);
    browser.shortcut_capture = Some(ShortcutCaptureState::new(
        ShortcutAction::NewTab.into(),
        CaptureSlot::Add,
    ));
    let mut window = open(&browser);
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
    let mut window = open(&browser);
    let open = window.words("Open");
    let below = window.words("Smart Extract Here");
    window.press(open);
    // 拖过第四项的中线。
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
                to: 3,
            }]
        ),
        "{sent:?}"
    );
    // 不等主窗口交回新快照，第三个位置上已经是它。
    assert_eq!(window.words("Open").1.round(), below.1.round());
}

#[test]
fn dragging_a_window_button_past_the_middle_sends_it_to_the_other_side() {
    let mut window = open(&browser_on(SettingsCategory::Appearance));
    let bar = |window: &Opened| {
        window
            .runtime
            .bounds_of::<tondo_ui::ReorderBar<WindowsApp>>(window.window)[0]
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
    let mut window = open(&browser_on(SettingsCategory::About));
    window.click(corner);
    assert!(window.sent().is_empty(), "关闭在右边时左上角是窗口的名字");
    let mut config = crate::config::default_user_config();
    config
        .window_controls
        .place(WindowControlKind::Close, WindowControlSide::Left, None);
    let browser = browser_with_settings(config);
    let mut window = open(&browser);
    window.click(corner);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::SideWindowClosed(SideWindow::Settings)]
        ),
        "{sent:?}"
    );
}

#[test]
fn typing_in_a_field_keeps_the_draft_and_reports_each_change() {
    let mut browser = browser_on(SettingsCategory::Transfer);
    browser.transfer_port_input = "53317".to_owned();
    let mut window = open(&browser);
    let fields = window.spots(Role::TextInput);
    // 分类栏的搜索框后面第一个是端口的框（PIN 没开）。
    window.click(fields[1]);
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

fn two_verified_phones() -> Vec<VerifiedTransferDevice> {
    ["AA11", "BB22"]
        .map(|start| VerifiedTransferDevice {
            fingerprint: start.repeat(16),
            alias: "手机".to_owned(),
        })
        .into()
}

/// 同名的两台各有各的「取消验证」，按哪台去掉哪台。
#[test]
fn each_verified_device_can_be_forgotten_on_its_own() {
    let mut config = crate::config::default_user_config();
    config.transfer_verified_devices = two_verified_phones();
    let mut browser = browser_with_settings(config);
    browser.selected_settings_category = SettingsCategory::Transfer;
    let mut window = open_at(snapshot_of(&browser), (WIDTH, 1000));
    let buttons = window.spots(Role::Button);
    window.click(buttons[buttons.len() - 1]);

    let sent = window.sent();
    let [Message::Transfer(TransferMessage::VerificationForgotten(fingerprint))] = sent.as_slice()
    else {
        panic!("{sent:?}");
    };
    assert_eq!(*fingerprint, "BB22".repeat(16));

    let _runtime = executor().enter();
    drop(browser.update(sent[0].clone()));
    assert_eq!(
        browser.user_config().transfer_verified_devices,
        two_verified_phones()[..1]
    );
}

#[test]
fn a_field_changed_but_not_entered_has_a_confirm_button_beside_it() {
    let mut browser = browser_on(SettingsCategory::Transfer);
    browser.transfer_port_input = "53317".to_owned();
    let mut clean = open(&browser);
    browser.transfer_port_input = "53318".to_owned();
    let mut changed = open(&browser);
    // 没改的连收起来的「确定」都不在（Tab、读屏软件落不到它上面）；改过的框给它让出地方。
    assert_eq!(
        changed.spots(Role::Button).len(),
        clean.spots(Role::Button).len() + 1
    );
    let (wide, narrow) = (
        clean.spots(Role::TextInput)[1],
        changed.spots(Role::TextInput)[1],
    );
    assert!(narrow.0 < wide.0, "{wide:?} {narrow:?}");
}

#[test]
fn only_a_size_the_user_dragged_is_reported() {
    let mut window = open(&browser_on(SettingsCategory::About));
    window.resize((1000, 720), 1.25);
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
    window.resize((1600, 1120), 1.25);
    let sent = window.sent();
    assert!(
        !sent
            .iter()
            .any(|message| matches!(message, Message::SettingsWindowResized(_))),
        "{sent:?}"
    );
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
    let mut window = SettingsWindow::open(zoom, measured, &[laptop]);
    assert_eq!(
        (window.screen, window.size()),
        (Some((2048, 1152)), (1000, 720))
    );
    let elsewhere = Some((3840.0 / zoom, 2160.0 / zoom));
    assert_eq!(
        SettingsWindow::open(zoom, elsewhere, &[laptop]).size(),
        (744, 684),
        "别的屏幕上没记过：默认大小"
    );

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
/// 四张，窄到放不下才少排几张。各种缩放、侧栏嵌入还是悬浮都这样：在这页换侧栏的样子时，下面的不跳。
#[test]
fn color_schemes_span_the_rows_evenly_at_any_width() {
    let (default_width, height) = super::chrome::initial_size(None, None);
    let layouts = [(default_width, 4), (1000, 4), (640, 3)];
    let styles = SidebarStyle::ALL.map(|style| layouts.map(|layout| (style, layout)));
    for (style, (width, per_line)) in styles.into_iter().flatten() {
        for scale in [1.0, 1.25, 1.5, 2.0, 1.25 * 14.0 / 13.0] {
            let mut config = crate::config::default_user_config();
            config.sidebar_style = style;
            let mut browser = browser_with_settings(config);
            browser.selected_settings_category = SettingsCategory::Appearance;
            let mut window = open(&browser);
            window.resize((width, height), scale);
            let cards = window
                .runtime
                .bounds_of::<tondo_ui::OptionCard<WindowsApp>>(window.window);
            let line: Vec<_> = cards.iter().filter(|card| card.y == cards[0].y).collect();
            let rule = window.runtime.bounds_of::<tondo_ui::Rule>(window.window)[0];
            let (first, last) = (line[0], line[line.len() - 1]);
            let (left, right) = (rule.x - first.x, last.right() - rule.right());
            let at = format!("{style:?} {width} 宽、放大 {scale}：{line:?} {rule:?}");
            assert_eq!(line.len(), per_line, "{at}");
            assert!(left > 0 && (left - right).abs() <= 1, "{at}");
            // 有的名字下面多一行说明：同一行的照样一样高，下一行整个往下让，不往矮的那张底下钻。
            assert!(
                window.find("Not set by the system").is_some(),
                "头一行有一张多一行"
            );
            for line in cards.chunks(per_line) {
                let mut sides = line.iter().map(|card| (card.y, card.bottom()));
                let first = sides.next();
                assert!(sides.all(|side| Some(side) == first), "{at}：{line:?}");
            }
        }
    }
}

/// 拖着「窗口透明度」：百分数跟着手走，主窗口一路听到，松手才说定了；拖出头停在最透的那一档。
#[test]
fn dragging_the_transparency_is_heard_all_the_way_and_settles_on_release() {
    let mut window = open(&browser_on(SettingsCategory::Appearance));
    window.resize((1000, 1400), 1.0);
    // 改大小也报了一条。
    window.sent();
    let track = window
        .runtime
        .bounds_of::<tondo_ui::Slider<WindowsApp>>(window.window)[0];
    let y = f64::from(track.y + track.height / 2);
    window.press((f64::from(track.x), y));
    window.words("0%");
    let end = (f64::from(track.right() + 40), y);
    window.send(InputEvent::PointerMoved { x: end.0, y: end.1 });
    window.words("30%");
    let at = |percent| WindowTransparency::from_percent(percent).expect("在范围里");
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::WindowTransparencyChanged(none), Message::WindowTransparencyChanged(most)]
                if (*none, *most) == (at(0), at(WindowTransparency::MAX_PERCENT))
        ),
        "{sent:?}"
    );
    window.release(end);
    let sent = window.sent();
    assert!(
        matches!(sent.as_slice(), [Message::WindowStyleSettled]),
        "{sent:?}"
    );
}

/// 「圆角」从照常拖到头是直角。
#[test]
fn dragging_the_corners_to_the_start_makes_them_square() {
    let mut window = open(&browser_on(SettingsCategory::Appearance));
    window.resize((1000, 1400), 1.0);
    window.sent();
    window.words("100%");
    let track = window
        .runtime
        .bounds_of::<tondo_ui::Slider<WindowsApp>>(window.window)[1];
    let start = (f64::from(track.x), f64::from(track.y + track.height / 2));
    window.press(start);
    window.release(start);
    window.words("0%");
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::CornerRoundnessChanged(square), Message::WindowStyleSettled]
                if square.percent() == 0
        ),
        "{sent:?}"
    );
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
    let mut window = open(&browser);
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
    let tree = window.runtime.accessibility_tree(window.window);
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

/// 没了焦点就关时「切换文件时关闭」点不动；关掉那一条以后点一下就换。
#[test]
fn closing_on_a_file_switch_is_a_choice_only_without_closing_on_focus_loss() {
    use crate::config::PreviewAutoClose;
    for on_focus_loss in [true, false] {
        let mut config = crate::config::default_user_config();
        config.preview_auto_close = PreviewAutoClose {
            on_focus_loss,
            on_file_switch: true,
        };
        let mut browser = browser_with_settings(config);
        browser.selected_settings_category = SettingsCategory::Preview;
        let mut window = open(&browser);
        let switches = window.spots(Role::Switch);

        window.click(switches[1]);
        let sent = window.sent();
        assert_eq!(
            matches!(sent.as_slice(), [Message::PreviewAutoCloseSelected(to)] if !to.on_file_switch),
            !on_focus_loss,
            "{sent:?}"
        );

        window.click(switches[0]);
        let sent = window.sent();
        assert!(
            matches!(sent.as_slice(), [Message::PreviewAutoCloseSelected(to)] if to.on_focus_loss != on_focus_loss),
            "{sent:?}"
        );
    }
}

/// 正在一步的框里打字时按 Alt+↑：那一步挪上去，焦点、打到一半的字都跟着它，接着打的还是它。
#[test]
fn a_step_moved_with_the_keyboard_takes_what_is_being_typed_along() {
    use crate::actions::editor::{DraftEdit, StepKind};
    use crate::app::actions::{ActionMessage, EditorMessage};
    let mut browser = browser_on(SettingsCategory::Actions);
    let types = browser.action_library.types();
    let values = RunValues::starting_now();
    let mut editor = ActionEditor::from_template(ActionTemplate::ALL[0], types, values);
    editor.draft.steps.clear();
    for edit in [
        DraftEdit::StepAdded,
        DraftEdit::StepAdded,
        DraftEdit::StepKind(1, StepKind::Run),
    ] {
        editor.draft.apply(edit, types);
    }
    browser.settings_subpage = Some(SettingsSubpage::ActionEditor(Box::new(editor)));
    let mut window = open_at(snapshot_of(&browser), (900, 1400));
    let second = window.words("Step 2");
    let fields = window.spots(Role::TextInput);
    let command = fields.into_iter().find(|field| field.1 > second.1);
    window.click(command.expect("命令的框在第二步里"));
    window.type_text("ls");
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    window.key(Key::Up, None, alt);
    window.type_text(" -a");
    let edits: Vec<DraftEdit> = window
        .sent()
        .into_iter()
        .filter_map(|message| match message {
            Message::Action(ActionMessage::Editor(EditorMessage::Edit(edit))) => Some(edit),
            _ => None,
        })
        .collect();
    assert!(
        edits.contains(&DraftEdit::StepMoved { from: 1, to: 0 }),
        "{edits:?}"
    );
    let typed = DraftEdit::StepText(0, "ls -a".to_owned());
    assert_eq!(edits.last(), Some(&typed), "{edits:?}");
}

#[test]
fn an_extension_tag_removes_itself() {
    let mut browser = browser_on(SettingsCategory::Preview);
    let documents = crate::config::PreviewFileSizeKind::ALL
        .iter()
        .position(|kind| *kind == crate::config::PreviewFileSizeKind::Document)
        .expect("有文档这一类");
    browser.preview_extension_expanded[documents] = true;
    let mut window = open(&browser);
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
    let mut window = open(&browser);
    let reset = window.words("Reset");
    window.click(reset);
    let asked = crate::model::SettingsReset::PreviewExtensions(documents);
    assert!(
        matches!(window.sent().as_slice(), [Message::SettingsResetRequested(reset)] if *reset == asked)
    );
    // 主窗口记下了，确认框开着：Esc 取消，确认按钮确认。
    browser.settings_reset = Some(asked);
    let mut window = open(&browser);
    window.words("Restore Defaults?");
    window.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SettingsResetCanceled]
    ));
    let mut window = open(&browser);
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
    let mut window = open(&browser);
    window.key(Key::Escape, None, Modifiers::default());
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SearchServiceForceRestartCanceled]
    ));
}

/// 主窗口导出了句柄：设置窗口挂在它下面（合成器当对话框浮在主窗口上）；没导出时是独立的顶层窗口。
#[test]
fn the_settings_window_hangs_under_the_exported_main_window() {
    let mut browser = browser_with_settings(crate::config::default_user_config());
    let mut opened = open(&browser);
    assert!(opened
        .runtime
        .windows()
        .iter()
        .all(|window| window.parent.is_none()));
    let parent = tondo::Parent::Wayland("主窗口".to_owned());
    browser.main_window_export = Some(parent.clone());
    let mut opened = open(&browser);
    let windows = opened.runtime.windows();
    assert!(!windows.is_empty());
    assert!(windows
        .iter()
        .all(|window| window.parent.as_ref() == Some(&parent)));
}
