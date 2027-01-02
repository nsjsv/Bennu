//! 口袋（[`crate::pocket`]）：照片从口里升上来，走了沉下去，换了几张先沉再升，同一张换清楚的原地换。

use std::cell::RefCell;

use super::harness::Harness;
use crate::{container, pocket, space, App, Element, Image, Photo, Tone, WindowId};

const SIDE: i32 = 160;
/// 口的高度，和照片正中的竖线。
const MOUTH: i32 = 79;
const MIDDLE: i32 = SIDE / 2;

const RED: [u8; 3] = [200, 20, 20];
const BLUE: [u8; 3] = [20, 20, 200];

/// 照片给了口袋，自己不留。
struct Folder(RefCell<Vec<Photo>>);

impl App for Folder {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let sheet = |tone| {
            container(space(0, 0))
                .width(SIDE as f32)
                .height(SIDE as f32)
                .background(tone)
        };
        let front = move || {
            let covered = container(sheet(Tone::AccentSoft)).padding(crate::Edges {
                top: MOUTH as f32,
                ..crate::Edges::ZERO
            });
            covered.into()
        };
        pocket(sheet(Tone::Card), front, self.0.take())
    }
}

fn photo(key: u64, [r, g, b]: [u8; 3], side: u32) -> Photo {
    let pixels = [r, g, b, 255].repeat((side * side) as usize);
    let image = Image::from_rgba(side, side, pixels).expect("每像素四个字节");
    (key, Some(image))
}

fn folder(photos: Vec<Photo>) -> Harness<Folder> {
    let mut harness = Harness::new(Folder(photos.into()), SIDE as u32, SIDE as u32);
    harness.frame();
    harness
}

/// 正中那条线上，`color` 露出来几个像素。
fn seen(harness: &Harness<Folder>, [r, g, b]: [u8; 3]) -> i32 {
    let shown = |y: &i32| {
        let pixel = harness.pixel(MIDDLE, *y);
        [pixel[0], pixel[1], pixel[2]] == [r, g, b]
    };
    let rows = (0..SIDE).filter(shown).count() as i32;
    assert!((MOUTH + 1..SIDE).all(|y| !shown(&y)), "口以下的被压着");
    rows
}

#[test]
fn photos_rise_out_of_the_mouth_and_sink_back() {
    let mut harness = folder(Vec::new());
    harness.change(|folder| *folder.0.get_mut() = vec![photo(1, RED, 30)]);
    let mut way = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        way.push(seen(&harness, RED));
    }
    assert!(way.is_sorted() && way.len() > 5, "{way:?}");
    let risen = *way.last().expect("走了几帧");
    assert!((40..MOUTH).contains(&risen), "{way:?}");

    harness.change(|folder| folder.0.get_mut().clear());
    harness.frame();
    harness.frame();
    assert!((1..risen).contains(&seen(&harness, RED)), "往下走着");
    harness.settle();
    assert_eq!(seen(&harness, RED), 0);
}

#[test]
fn other_photos_wait_until_the_old_ones_are_down() {
    let mut harness = folder(vec![photo(1, RED, 30)]);
    assert!(seen(&harness, RED) > 40, "一开始就有的已经升好了");
    harness.change(|folder| *folder.0.get_mut() = vec![photo(2, BLUE, 30)]);
    while harness.wants_frame() {
        harness.frame();
        let both = seen(&harness, RED) > 0 && seen(&harness, BLUE) > 0;
        assert!(!both, "不叠在一起");
    }
    assert!(seen(&harness, BLUE) > 40);
}

/// 没到齐以前露着原来的；先到的由口袋拿着，到齐了一起露。
#[test]
fn photos_that_come_early_are_held_until_all_are_here() {
    let mut harness = folder(vec![photo(1, RED, 30)]);
    let risen = seen(&harness, RED);
    let early = photo(2, BLUE, 30);
    let watch = early.1.as_ref().expect("解好了").watch();
    harness.change(|folder| *folder.0.get_mut() = vec![early, (3, None)]);
    harness.settle();
    assert_eq!(seen(&harness, RED), risen);
    harness.change(|folder| *folder.0.get_mut() = vec![(2, watch.image()), photo(3, BLUE, 30)]);
    harness.settle();
    assert!(seen(&harness, BLUE) > 40, "别处不留着，也等得齐");
}

#[test]
fn a_sharper_copy_of_the_same_photo_stays_up() {
    let mut harness = folder(vec![photo(1, RED, 30)]);
    let risen = seen(&harness, RED);
    harness.change(|folder| *folder.0.get_mut() = vec![photo(1, BLUE, 90)]);
    harness.frame();
    assert_eq!(seen(&harness, BLUE), risen);
}

#[test]
fn photos_behind_show_an_edge_above_the_ones_in_front() {
    let harness = folder(vec![photo(1, RED, 30), photo(2, BLUE, 30)]);
    let (front, behind) = (seen(&harness, RED), seen(&harness, BLUE));
    assert!(behind > 5 && front > 2 * behind, "{front} {behind}");
}
