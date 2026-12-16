//! 输入框后面时有时无的确定按钮（[`crate::reveal`]）：改了以后跟着让开的边滑进来、弹一下，交了滑出去；收好了不在树里。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::Application;

use super::harness::Harness;
use crate::{
    button, column, fill, reveal, row, text_input, App, Button, Element, TextInput, WindowId,
    MAIN_WINDOW,
};

/// 改过没交时后面多一个「确定」。
struct Entry {
    draft: String,
    saved: String,
}

impl App for Entry {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let save = button("OK").on_press(|app: &mut Entry| app.saved = app.draft.clone());
        column![row(vec![
            text_input(self.draft.as_str())
                .width(fill())
                .on_change(|app: &mut Entry, text| app.draft = text)
                .into(),
            reveal((self.draft != self.saved).then(|| save.into()))
                .gap(6.0)
                .into(),
        ])
        .width(240.0)]
        .padding(12)
        .into()
    }
}

fn entry(draft: &str, saved: &str) -> Harness<Entry> {
    let app = Entry {
        draft: draft.into(),
        saved: saved.into(),
    };
    Harness::new(app, 300, 100)
}

fn field_width(harness: &Harness<Entry>) -> i32 {
    harness.runtime.bounds_of::<TextInput<Entry>>(MAIN_WINDOW)[0].width
}

fn buttons(harness: &Harness<Entry>) -> Vec<(tondo::Rect, f32)> {
    let runtime = &harness.runtime;
    runtime
        .bounds_of::<Button<Entry>>(MAIN_WINDOW)
        .into_iter()
        .zip(runtime.opacities_of::<Button<Entry>>(MAIN_WINDOW))
        .collect()
}

#[test]
fn the_button_slides_in_with_the_edge_bounces_and_the_field_gives_way() {
    let mut harness = entry("", "");
    harness.settle();
    assert!(buttons(&harness).is_empty(), "没改过：不在树里");
    let wide = field_width(&harness);
    assert_eq!(wide, 240);
    harness.change(|app| app.draft = "x".into());
    // 应用改了值以后那一帧排版时才知道，下一帧起动。每一帧：框多宽、按钮在哪、多浓。
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        if let [(button, shown)] = buttons(&harness)[..] {
            if field_width(&harness) < wide {
                frames.push((field_width(&harness), button.x, shown));
            }
        }
    }
    let [(button, shown)] = buttons(&harness)[..] else {
        panic!("出来了一个按钮");
    };
    let narrow = wide - button.width - 6;
    assert_eq!((field_width(&harness), shown), (narrow, 1.0));
    assert_eq!(button.right(), 12 + 240, "贴着这一排的尾巴");
    let (first_width, first_x, first_shown) = frames[0];
    assert!(
        first_width < wide && first_width > narrow && first_x > button.x,
        "框一点点让开，按钮跟着那道边从后面滑进来：{frames:?}"
    );
    assert!(first_shown > 0.0 && first_shown < 1.0, "淡入着：{frames:?}");
    let narrowest = frames.iter().map(|frame| frame.0).min().expect("动了几帧");
    let farthest = frames.iter().map(|frame| frame.1).min().expect("动了几帧");
    assert!(
        narrowest < narrow && narrow - narrowest <= (button.width + 6) / 5 && farthest < button.x,
        "冲过头一点再弹回：{frames:?}"
    );
}

#[test]
fn once_tucked_away_the_button_leaves_the_tree() {
    // 打开时就改过没交：直接开着，不从零撑开。
    let mut harness = entry("53318", "53317");
    harness.frame();
    let [(button, shown)] = buttons(&harness)[..] else {
        panic!("开着");
    };
    assert_eq!(shown, 1.0);
    assert_eq!(field_width(&harness), 240 - button.width - 6);
    harness.settle();
    // 交了：缩回去、淡掉，收好以后从树里拿掉（Tab、读屏软件不会落到它上面），框回到原来的宽。
    harness.click(f64::from(button.x) + 8.0, f64::from(button.y) + 8.0);
    harness.frames(2);
    let [(leaving, _)] = buttons(&harness)[..] else {
        panic!("正在收");
    };
    assert!(
        leaving.x > button.x && field_width(&harness) > 240 - button.width - 6,
        "平平地滑出去，框跟着长回来"
    );
    harness.settle();
    assert!(buttons(&harness).is_empty());
    assert_eq!(field_width(&harness), 240);
}

#[test]
fn with_reduced_motion_the_button_appears_at_once() {
    let mut harness = entry("", "");
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    harness.settle();
    harness.change(|app| app.draft = "x".into());
    harness.frames(2);
    let [(button, shown)] = buttons(&harness)[..] else {
        panic!("出来了一个按钮");
    };
    assert_eq!(
        (field_width(&harness), shown),
        (240 - button.width - 6, 1.0)
    );
    assert!(!harness.wants_frame());
    tondo::set_reduced_motion(false);
}
