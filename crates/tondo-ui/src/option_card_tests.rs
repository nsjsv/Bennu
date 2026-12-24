//! 几张卡片里选一张（[`crate::option_card`]）：选着的那张右上角弹出强调色的勾，换一张时旧的缩掉、新的弹出来；打开时
//! 选着的直接在。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Application, Color};

use super::harness::Harness;
use crate::{option_card, row, space, App, Element, OptionCard, WindowId, MAIN_WINDOW};

struct Schemes {
    chosen: usize,
}

impl App for Schemes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let cards = (0..2)
            .map(|index| {
                option_card(space(80, 50), self.chosen == index)
                    .padding(8.0)
                    .on_press(move |app: &mut Schemes| app.chosen = index)
                    .into()
            })
            .collect();
        row(cards).gap(10.0).padding(10).into()
    }
}

fn schemes(chosen: usize) -> Harness<Schemes> {
    let mut harness = Harness::new(Schemes { chosen }, 300, 120);
    harness.frame();
    harness
}

fn cards(harness: &Harness<Schemes>) -> Vec<tondo::Rect> {
    harness
        .runtime
        .bounds_of::<OptionCard<Schemes>>(MAIN_WINDOW)
}

/// 第 `index` 张卡片上勾的中心那一点的颜色：内容（80 宽）右上角往里 6、勾 20 宽。
fn badge(harness: &Harness<Schemes>, index: usize) -> [u8; 4] {
    let card = cards(harness)[index];
    harness.pixel(card.x + 8 + 80 - 6 - 10, card.y + 8 + 6 + 10 - 6)
}

fn opaque(color: Color) -> [u8; 4] {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    [byte(color.r), byte(color.g), byte(color.b), 255]
}

#[test]
fn the_chosen_card_shows_its_check_from_the_start() {
    let harness = schemes(1);
    let accent = opaque(harness.runtime.common.shared.theme.palette.accent);
    assert_eq!(badge(&harness, 1), accent, "打开时选着的直接有勾，不弹");
    assert_ne!(badge(&harness, 0), accent);
}

#[test]
fn choosing_another_card_pops_its_check_and_shrinks_the_old_one() {
    let mut harness = schemes(0);
    harness.settle();
    let accent = opaque(harness.runtime.common.shared.theme.palette.accent);
    let empty = badge(&harness, 1);
    let second = cards(&harness)[1];
    harness.click(f64::from(second.x + 20), f64::from(second.y + 40));
    assert_eq!(harness.runtime.app().chosen, 1);
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        frames.push((badge(&harness, 0), badge(&harness, 1)));
    }
    assert_eq!(badge(&harness, 1), accent);
    assert_eq!(badge(&harness, 0), empty, "旧的那张没有勾了");
    assert!(frames.len() > 3, "弹出来、缩掉要几帧：{}", frames.len());
}

#[test]
fn with_reduced_motion_the_check_moves_at_once() {
    let mut harness = schemes(0);
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    let accent = opaque(harness.runtime.common.shared.theme.palette.accent);
    harness.change(|app| app.chosen = 1);
    harness.frames(2);
    assert_eq!(badge(&harness, 1), accent);
    assert_ne!(badge(&harness, 0), accent);
    tondo::set_reduced_motion(false);
}
