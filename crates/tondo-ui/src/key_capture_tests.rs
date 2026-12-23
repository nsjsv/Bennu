//! 快捷键的一个键（[`crate::key_capture`]）：点了就地变成录键的样子、拿焦点收所有键，按住修饰键实时显示、宽度跟着走，
//! 录好了同一块变回按钮。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Application, Color, InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{button, key_capture, row, App, Element, KeyCapture, WindowId, MAIN_WINDOW};

/// 一个动作的几个键，正在录第几个；最前面一个「取消」。
struct Keys {
    labels: Vec<String>,
    recording: Option<usize>,
    keys: Vec<Key>,
}

impl App for Keys {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut children = vec![Element::from(
            button("取消").on_press(|app: &mut Keys| app.recording = None),
        )];
        for (index, label) in self.labels.iter().enumerate() {
            children.push(
                key_capture(label.as_str(), self.recording == Some(index))
                    .placeholder("按键")
                    .on_press(move |app: &mut Keys| app.recording = Some(index))
                    .on_key(|app: &mut Keys, input| app.keys.push(input.key))
                    .into(),
            );
        }
        row(children).gap(8.0).padding(12).into()
    }
}

fn keys(recording: Option<usize>) -> Harness<Keys> {
    let app = Keys {
        labels: vec!["F2".into(), "Ctrl+R".into()],
        recording,
        keys: Vec::new(),
    };
    let mut harness = Harness::new(app, 400, 100);
    harness.settle();
    harness
}

fn first_key(harness: &Harness<Keys>) -> tondo::Rect {
    harness.runtime.bounds_of::<KeyCapture<Keys>>(MAIN_WINDOW)[0]
}

/// 第一个键左边留白里的颜色（没有字）。
fn fill(harness: &Harness<Keys>) -> [u8; 4] {
    let bounds = first_key(harness);
    harness.pixel(bounds.x + 6, bounds.y + bounds.height / 2)
}

fn opaque(color: Color) -> [u8; 4] {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    [byte(color.r), byte(color.g), byte(color.b), 255]
}

fn key(harness: &mut Harness<Keys>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

#[test]
fn pressing_a_key_starts_recording_in_place_and_turns_it_to_the_accent() {
    let mut harness = keys(None);
    let palette = harness.runtime.common.shared.theme.palette;
    let plain = harness.on_window(palette.high);
    assert_eq!(fill(&harness), plain, "平常和普通按钮一样");
    let ids = harness
        .tree()
        .collect(|widget| widget.as_any().is::<KeyCapture<Keys>>());
    let bounds = first_key(&harness);
    harness.click(f64::from(bounds.x) + 6.0, f64::from(bounds.y) + 6.0);
    assert_eq!(harness.runtime.app().recording, Some(0));
    let mut fills = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        fills.push(fill(&harness));
    }
    assert_eq!(fill(&harness), opaque(palette.accent), "录着是强调色实底");
    assert!(
        fills
            .iter()
            .any(|color| *color != plain && *color != opaque(palette.accent)),
        "颜色平滑过去：{fills:?}"
    );
    assert_eq!(
        harness
            .tree()
            .collect(|widget| widget.as_any().is::<KeyCapture<Keys>>()),
        ids,
        "就地变，还是那个控件"
    );
    // 拿着焦点：Tab、回车也交给应用。
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Enter);
    assert_eq!(harness.runtime.app().keys, vec![Key::Tab, Key::Enter]);
}

#[test]
fn held_modifiers_show_up_live_and_the_width_follows() {
    let mut harness = keys(Some(0));
    let waiting = first_key(&harness).width;
    harness.send(InputEvent::Modifiers(Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::default()
    }));
    let mut widths = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        widths.push(first_key(&harness).width);
    }
    let held = first_key(&harness).width;
    assert!(
        held > waiting,
        "「Ctrl+Shift+…」比「按键」宽：{waiting} → {held}"
    );
    assert!(
        widths.windows(2).all(|pair| pair[0] <= pair[1]) && widths[0] < held,
        "宽度顺着走过去：{widths:?}"
    );
    // 松开修饰键回到「按键」。
    harness.send(InputEvent::Modifiers(Modifiers::default()));
    harness.settle();
    assert_eq!(first_key(&harness).width, waiting);
}

#[test]
fn a_recorded_key_turns_the_same_control_back_into_a_button() {
    let mut harness = keys(Some(0));
    let palette = harness.runtime.common.shared.theme.palette;
    let ids = harness
        .tree()
        .collect(|widget| widget.as_any().is::<KeyCapture<Keys>>());
    harness.change(|app| {
        app.labels[0] = "Ctrl+Shift+F5".into();
        app.recording = None;
    });
    harness.settle();
    assert_eq!(fill(&harness), harness.on_window(palette.high));
    assert_eq!(
        harness
            .tree()
            .collect(|widget| widget.as_any().is::<KeyCapture<Keys>>()),
        ids
    );
    key(&mut harness, Key::Enter);
    assert!(harness.runtime.app().keys.is_empty(), "不录了就不再收键");
}

#[test]
fn a_key_capture_takes_every_key_until_it_goes_away() {
    let mut harness = keys(Some(1));
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Enter);
    key(&mut harness, Key::Modifier);
    assert_eq!(
        harness.runtime.app().keys,
        vec![Key::Tab, Key::Enter, Key::Modifier]
    );
    // 点「取消」：按下那一刻还在录，按钮照常点到。
    let cancel = harness.bounds_at(15.0, 20.0);
    harness.click(f64::from(cancel.x + 5), f64::from(cancel.y + 5));
    harness.settle();
    assert_eq!(harness.runtime.app().recording, None);
    key(&mut harness, Key::Enter);
    assert_eq!(harness.runtime.app().keys.len(), 3, "不录了就不再收键");
}

#[test]
fn with_reduced_motion_recording_looks_right_at_once() {
    let mut harness = keys(None);
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    let palette = harness.runtime.common.shared.theme.palette;
    harness.change(|app| app.recording = Some(0));
    harness.frames(2);
    assert_eq!(fill(&harness), opaque(palette.accent));
    assert!(!harness.wants_frame());
    tondo::set_reduced_motion(false);
}
