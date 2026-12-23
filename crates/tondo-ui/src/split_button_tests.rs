//! 从输入框尾巴上扯下来的确定按钮（[`crate::split_button`]）：先连着框被拉出来，拉到头断开、果冻似的弹成按钮，停稳换成
//! 真按钮；交了贴回框上被吞回去，收好了不在树里。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::Application;

use super::harness::Harness;
use crate::{
    column, fill, row, split_button, text_input, App, Button, Element, SplitButton, TextInput,
    WindowId, MAIN_WINDOW,
};

/// 改过没交时后面多一个「OK」。
struct Entry {
    draft: String,
    saved: String,
}

impl App for Entry {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![row(vec![
            text_input(self.draft.as_str())
                .width(fill())
                .on_change(|app: &mut Entry, text| app.draft = text)
                .into(),
            split_button("OK", self.draft != self.saved)
                .on_press(|app: &mut Entry| app.saved = app.draft.clone())
                .gap(6.0)
                .into(),
        ])
        .width(240.0)]
        .padding(12)
        .into()
    }
}

/// 框的竖着的中线（框 40 高，从 12 开始）。
const MIDDLE: i32 = 32;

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

/// 真按钮：在哪、多浓。
fn real(harness: &Harness<Entry>) -> Vec<(tondo::Rect, f32)> {
    let runtime = &harness.runtime;
    runtime
        .bounds_of::<Button<Entry>>(MAIN_WINDOW)
        .into_iter()
        .zip(runtime.opacities_of::<Button<Entry>>(MAIN_WINDOW))
        .collect()
}

fn torn(harness: &Harness<Entry>) -> bool {
    let tree = harness.tree();
    let id = tree.collect(|widget| widget.as_any().is::<SplitButton<Entry>>())[0];
    tree.widget(id)
        .as_any()
        .downcast_ref::<SplitButton<Entry>>()
        .expect("确定按钮")
        .torn()
}

/// 看着是同一个颜色：叠好了换上去的和一层层盖上去的，取整会差 1。
fn same_colour(one: [u8; 4], other: [u8; 4]) -> bool {
    one.iter()
        .zip(other)
        .all(|(one, other)| one.abs_diff(other) <= 1)
}

#[test]
fn the_button_is_pulled_out_of_the_field_and_snaps_off_like_jelly() {
    let mut harness = entry("", "");
    harness.settle();
    assert!(real(&harness).is_empty(), "没改过：不在树里");
    let field = harness.pixel(12 + 200, MIDDLE);
    harness.change(|app| app.draft = "x".into());
    // 每一帧：框多宽、断开了没有、真按钮多浓、框右边紧挨着的那个点是不是框的颜色、框右边那块上有没有字（中线上
    // 不止底色一种颜色）。
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        let width = field_width(&harness);
        let shown = real(&harness).first().map_or(0.0, |(_, shown)| *shown);
        let beside = harness.pixel(12 + width + 2, MIDDLE);
        let colors: std::collections::BTreeSet<[u8; 4]> = (12 + width + 8..12 + 240)
            .map(|x| harness.pixel(x, MIDDLE))
            .collect();
        frames.push((
            width,
            torn(&harness),
            shown,
            same_colour(beside, field),
            colors.len() > 3,
        ));
    }
    let [(button, 1.0)] = real(&harness)[..] else {
        panic!("停稳换成真按钮：{frames:?}");
    };
    let narrow = 240 - button.width - 6;
    assert_eq!(field_width(&harness), narrow);
    assert_eq!(button.right(), 12 + 240, "贴着这一排的尾巴");
    assert!(
        frames
            .iter()
            .any(|(width, torn, _, joined, _)| *width < 240 - 3 && !*torn && *joined),
        "框缩回去时让出来的地方还连着框、是同一块料：{frames:?}"
    );
    let torn = frames.iter().position(|frame| frame.1).expect("断开了");
    assert!(
        frames[..torn].iter().any(|frame| frame.0 < narrow),
        "框缩到比最后还里才断（拉到头）：{frames:?}"
    );
    assert!(
        frames[torn + 1..].iter().all(|frame| frame.4),
        "一断开就有字，断下来的不是一块空的：{frames:?}"
    );
    assert!(
        frames[..frames.len() - 1]
            .iter()
            .all(|frame| frame.2 == 0.0),
        "扯着、弹着的时候自己画，真按钮不露面：{frames:?}"
    );
    assert!(
        !same_colour(harness.pixel(12 + narrow + 3, MIDDLE), field),
        "断干净了：框和按钮中间空着"
    );
}

#[test]
fn submitting_draws_the_button_back_into_the_field_and_it_leaves_the_tree() {
    // 打开时就改过没交：直接是真按钮，不扯。
    let mut harness = entry("53318", "53317");
    harness.frame();
    let [(button, shown)] = real(&harness)[..] else {
        panic!("开着");
    };
    assert_eq!(
        (shown, field_width(&harness)),
        (1.0, 240 - button.width - 6)
    );
    harness.settle();
    let field = harness.pixel(12 + 60, 50);
    harness.click(f64::from(button.x) + 8.0, f64::from(button.y) + 8.0);
    assert_eq!(harness.runtime.app().saved, "53318", "点它和回车一样");
    harness.frames(2);
    let [(_, shown)] = real(&harness)[..] else {
        panic!("正在吞回去");
    };
    assert!(
        shown == 0.0 && field_width(&harness) > 240 - button.width - 6,
        "换回自己画，框长回来"
    );
    // 吞回去的每一帧：右头不伸出自己的地方，右上角一直是圆的（快吞完时那块比圆角还窄，连着的那截曾经方方地露在外面）。
    while harness.wants_frame() {
        harness.frame();
        let slot = harness.runtime.bounds_of::<SplitButton<Entry>>(MAIN_WINDOW)[0];
        if slot.width > 0 {
            assert_ne!(
                harness.pixel(slot.right() + 1, MIDDLE),
                field,
                "伸出去了：{slot:?}"
            );
            assert_ne!(
                harness.pixel(slot.right() - 1, 12),
                field,
                "右上角不圆：{slot:?}"
            );
        }
    }
    assert!(
        real(&harness).is_empty(),
        "吞完了不在树里（Tab、读屏软件落不到它上面）"
    );
    assert_eq!(field_width(&harness), 240);
}

#[test]
fn with_reduced_motion_the_button_is_there_at_once() {
    let mut harness = entry("", "");
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    harness.settle();
    harness.change(|app| app.draft = "x".into());
    harness.frames(3);
    let [(button, shown)] = real(&harness)[..] else {
        panic!("出来了");
    };
    assert_eq!(
        (field_width(&harness), shown),
        (240 - button.width - 6, 1.0)
    );
    assert!(!harness.wants_frame());
    tondo::set_reduced_motion(false);
}
