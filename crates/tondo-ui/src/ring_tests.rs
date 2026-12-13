//! 环形进度：有进度时滑到新的进度停住；转圈只在看得见时要帧。每一帧照样核对两条不变量（见
//! [`super::harness`]）。

use tondo::KeyInput;

use super::harness::Harness;
use crate::{column, progress_ring, scroll, space, App, Element, WindowId};

const WIDTH: u32 = 200;
const HEIGHT: u32 = 200;
/// 圆环直径、离左上角多远。
const SIZE: f32 = 40.0;
const PADDING: f32 = 10.0;

struct Copying {
    fraction: Option<f64>,
}

impl App for Copying {
    fn view(&self, _window: WindowId) -> Element<Self> {
        // 下面垫一大段，滚下去圆环就滚出去了。
        scroll(column![progress_ring(self.fraction).size(SIZE), space(0, 2000)].padding(PADDING))
            .into()
    }

    /// 任何键：进度换成一半。
    fn shortcut(&mut self, _window: WindowId, _key: &KeyInput) -> bool {
        self.fraction = Some(0.5);
        true
    }
}

fn copying(fraction: Option<f64>) -> Harness<Copying> {
    Harness::new(Copying { fraction }, WIDTH, HEIGHT)
}

/// 圆环上正右方、正左方那一点的像素（线宽中间）。
fn sides(harness: &Harness<Copying>) -> ([u8; 4], [u8; 4]) {
    let middle = (PADDING + SIZE / 2.0) as i32;
    let inset = (SIZE / 16.0).round() as i32;
    let left = PADDING as i32 + inset;
    let right = (PADDING + SIZE) as i32 - inset - 1;
    (harness.pixel(right, middle), harness.pixel(left, middle))
}

#[test]
fn a_ring_glides_to_new_progress_and_rests() {
    let mut harness = copying(Some(0.0));
    harness.settle();
    let (empty_right, empty_left) = sides(&harness);
    assert_eq!(empty_right, empty_left, "还没走：两边都是底下那圈");
    harness.send(tondo::InputEvent::Key(KeyInput {
        key: tondo::Key::Other,
        text: Some("x".into()),
        modifiers: tondo::Modifiers::default(),
    }));
    harness.frames(2);
    assert!(harness.wants_frame(), "滑过去要几帧");
    harness.settle();
    let (right, left) = sides(&harness);
    assert_ne!(right, empty_right, "走到一半：右边这半圈画上了");
    assert_eq!(left, empty_left, "左边还没到");
}

#[test]
fn a_spinner_only_asks_for_frames_while_it_can_be_seen() {
    let mut harness = copying(None);
    harness.frames(10);
    assert!(harness.wants_frame(), "看得见时一直转");
    assert!(!harness.repainted().rects().is_empty());
    // 滚下去：圆环滚出去了，不再要帧。
    harness.wheel(100.0, 100.0, 5.0);
    harness.settle();
    assert!(!harness.wants_frame());
    // 滚回来接着转。
    harness.wheel(100.0, 100.0, -5.0);
    harness.frames(60);
    assert!(harness.wants_frame());
    assert!(!harness.repainted().rects().is_empty(), "露出来又转起来");
}
