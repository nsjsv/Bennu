//! 横着变宽变窄的东西（[`crate::stretch`]）：顺着变宽、变窄，旁边占剩下的跟着让，地方不够时不超出去；收起的收到零
//! 才拿掉。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::InputEvent;

use super::harness::Harness;
use crate::{fill, row, stretch, text_input, App, Element, Stretch, TextInput, WindowId};
use crate::{Space, MAIN_WINDOW};

struct Bar {
    /// 输入框多宽；没有就是收着。
    field: Option<f32>,
}

impl App for Bar {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let field = self.field.map(|_| text_input("").width(fill()).into());
        let width = self.field.unwrap_or_default();
        row![crate::space(fill(), 10.0), stretch(field, width)]
            .width(fill())
            .into()
    }
}

fn bar(field: Option<f32>) -> Harness<Bar> {
    let mut harness = Harness::new(Bar { field }, 300, 60);
    harness.settle();
    harness
}

/// 输入框、旁边占剩下的各多宽。
fn widths(harness: &Harness<Bar>) -> (i32, i32) {
    let runtime = &harness.runtime;
    let field = runtime.bounds_of::<Stretch<Bar>>(MAIN_WINDOW)[0].width;
    for input in runtime.bounds_of::<TextInput<Bar>>(MAIN_WINDOW) {
        assert_eq!(input.width, field);
    }
    (field, runtime.bounds_of::<Space>(MAIN_WINDOW)[0].width)
}

/// 改成 `field` 以后每一帧的 [`widths`]。
fn frames_to(harness: &mut Harness<Bar>, field: Option<f32>) -> Vec<(i32, i32)> {
    harness.change(|app| app.field = field);
    let mut seen = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        seen.push(widths(harness));
    }
    assert!(seen.iter().all(|(field, rest)| field + rest == 300));
    seen
}

fn on_the_way(seen: &[(i32, i32)], between: std::ops::Range<i32>) -> usize {
    let passing = seen.iter().filter(|(field, _)| between.contains(field));
    passing.count()
}

#[test]
fn it_glides_to_its_new_width_and_what_is_beside_it_makes_room() {
    let mut harness = bar(Some(80.0));
    assert_eq!(widths(&harness), (80, 220));
    let seen = frames_to(&mut harness, Some(200.0));
    assert!(seen.is_sorted_by(|a, b| a.0 <= b.0), "一路变宽：{seen:?}");
    assert!(on_the_way(&seen, 90..190) > 3);
    assert_eq!(seen.last(), Some(&(200, 100)));
}

#[test]
fn what_is_called_out_is_drawn_from_nothing_and_put_away_the_same_way() {
    let mut harness = bar(None);
    let inputs = |harness: &Harness<Bar>| {
        let runtime = &harness.runtime;
        runtime.bounds_of::<TextInput<Bar>>(MAIN_WINDOW).len()
    };
    assert_eq!((widths(&harness), inputs(&harness)), ((0, 300), 0));

    let out = frames_to(&mut harness, Some(200.0));
    assert!(out.is_sorted_by(|a, b| a.0 <= b.0), "一路拉开：{out:?}");
    assert!(on_the_way(&out, 10..190) > 3);
    assert_eq!(out.last(), Some(&(200, 100)));

    let away = frames_to(&mut harness, None);
    assert!(away.is_sorted_by(|a, b| a.0 >= b.0), "一路收窄：{away:?}");
    assert!(on_the_way(&away, 10..190) > 3);
    assert_eq!((widths(&harness), inputs(&harness)), ((0, 300), 0));
}

/// 刚要拉开、一帧都没画就又收起：一直收着，不冒出来一下再缩回去。
#[test]
fn putting_it_away_before_it_was_ever_drawn_shows_nothing() {
    let mut harness = bar(None);
    for field in [Some(80.0), None] {
        harness.change(|app| app.field = field);
        // 来了输入就重新描述一遍，不等下一帧。
        harness.send(InputEvent::PointerMoved { x: 5.0, y: 5.0 });
    }

    let seen = frames_to(&mut harness, None);

    assert!(seen.iter().all(|widths| *widths == (0, 300)), "{seen:?}");
}
