//! 大图和它底下那条小图（[`Swap::homing`](crate::Swap::homing)）：翻一张，原来的缩回自己那一格，新的从自己那一格长大，都画在最
//! 上面。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Image, Rect};

use super::harness::Harness;
use crate::{
    column, container, fill, filmstrip, image, morph, stage, swap, zoom_image, App, Element,
    Picture, Selection, WindowId, ZoomImage,
};

const COUNT: usize = 9;
/// 小图一格见方。
const SMALL: i32 = 60;

/// 大图清楚，小图只有几个像素；颜色不一样，看得出画的是哪一张。
struct Album {
    shown: usize,
    /// 单数、双数的各一种颜色。
    large: [Image; 2],
    small: Image,
    decoded: bool,
}

const LARGE_COLORS: [[u8; 4]; 2] = [[0, 0, 255, 255], [255, 0, 0, 255]];
const SMALL_COLOR: [u8; 4] = [0, 255, 0, 255];

/// 中间是 `color`，左边一条是黑的细格子：缩得粗和缩得清楚画出来不一样。
fn square(side: u32, color: [u8; 4]) -> Image {
    let pixel = |at: u32| {
        let (x, y) = (at % side, at / side);
        match x < side / 4 && (x + y) % 2 == 0 {
            true => [0, 0, 0, 255],
            false => color,
        }
    };
    let pixels = (0..side * side).flat_map(pixel).collect();
    Image::from_rgba(side, side, pixels).expect("每像素四个字节")
}

impl App for Album {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let shown = self.shown;
        let picture: Element<Self> = match self.decoded {
            true => image(self.large[shown % 2].clone())
                .width(fill())
                .height(fill())
                .into(),
            false => zoom_image(None, 1.0, 1.0).into(),
        };
        let picture = morph(("大图", shown), picture).grown_from(shown);
        let large = swap(Element::from(picture).key(shown)).homing(shown);
        let cell = (SMALL as f32, SMALL as f32);
        let strip = filmstrip(COUNT, cell, |album: &Album, index| {
            let small = image(album.small.clone()).width(fill()).height(fill());
            morph(index, small).grown_from(("大图", index)).into()
        })
        .selection(Selection::only(shown));
        stage(column![container(large).height(fill()), strip])
    }
}

/// 大图、第几个的小图，正淡掉的不算。
fn pictures(harness: &Harness<Album>) -> Vec<Rect> {
    let tree = harness.tree();
    tree.collect(|widget| widget.as_any().is::<Picture>())
        .into_iter()
        .filter(|id| !tree.is_inert(*id))
        .map(|id| tree.bounds(id))
        .collect()
}

fn album() -> Harness<Album> {
    let album = Album {
        shown: 3,
        large: LARGE_COLORS.map(|color| square(400, color)),
        small: square(80, SMALL_COLOR),
        decoded: true,
    };
    let mut harness = Harness::new(album, 600, 400);
    harness.settle();
    harness
}

/// 一帧帧画到停，每帧大图、第 3 个的小图多宽。
fn widths(harness: &mut Harness<Album>) -> Vec<(i32, i32)> {
    let mut seen = Vec::new();
    while harness.wants_frame() && seen.len() < 200 {
        harness.frame();
        let pictures = pictures(harness);
        seen.push((pictures[0].width, pictures[1 + 3].width));
    }
    assert!(!harness.wants_frame(), "{} 帧以后还在要帧", seen.len());
    seen
}

#[test]
fn turning_sends_the_old_picture_home_and_the_new_one_grows_out_of_its_place() {
    let mut harness = album();
    let at_rest = pictures(&harness);
    harness.change(|app| app.shown = 4);
    let seen = widths(&mut harness);
    let (large, small) = seen.into_iter().unzip::<_, _, Vec<_>, Vec<_>>();
    assert!(
        large[0] < at_rest[0].width / 3,
        "从小图那么大出发：{large:?}"
    );
    assert!(large.is_sorted(), "一路长大：{large:?}");
    assert_eq!(large.last(), Some(&at_rest[0].width));
    assert!(
        small[0] > at_rest[0].width * 2 / 3,
        "从大图那么大出发：{small:?}"
    );
    assert!(small.is_sorted_by(|a, b| a >= b), "一路缩小：{small:?}");
    assert_eq!(small.last(), Some(&SMALL));
}

/// 按住键连着翻（一秒三十张）：多快都飞，换走的每一张都从大图那里往回走，一路只变小，松手以后各在各的格子里。
#[test]
fn a_held_key_still_sends_every_picture_home() {
    let mut harness = album();
    let full = pictures(&harness)[0].width;
    let mut on_the_way = vec![Vec::new(); COUNT];
    for shown in 4..COUNT {
        harness.change(|app| app.shown = shown);
        for _ in 0..2 {
            harness.frame();
            let drawn = pictures(&harness);
            for (index, seen) in on_the_way.iter_mut().enumerate().take(shown).skip(3) {
                seen.push(drawn[1 + index].width);
            }
        }
    }
    for (index, seen) in on_the_way.iter().enumerate().skip(3).take(COUNT - 4) {
        assert!(
            seen[0] > SMALL * 3 / 2,
            "第 {index} 张从大图那里出发：{seen:?}"
        );
        assert!(
            seen.is_sorted_by(|a, b| a >= b),
            "第 {index} 张一路缩小：{seen:?}"
        );
    }
    harness.settle();
    let at_rest = pictures(&harness);
    assert_eq!(at_rest[0].width, full);
    assert!(at_rest[1..].iter().all(|small| small.width == SMALL));
}

/// 一张张慢慢翻：每一张都飞回去，换来的一直在它上面。
#[test]
fn turning_at_an_easy_pace_sends_each_picture_home() {
    let mut harness = album();
    let full = pictures(&harness)[0].width;
    for shown in 4..8 {
        harness.change(|app| app.shown = shown);
        harness.frame();
        let left = pictures(&harness)[shown];
        assert!(
            left.width > full * 9 / 10,
            "第 {} 张从大图那里出发：{left:?}",
            shown - 1
        );
        for _ in 0..25 {
            assert_eq!(middle_of_the_large(&harness), LARGE_COLORS[shown % 2]);
            harness.frame();
        }
    }
}

/// 一下下快按：每一张还是飞回去，只是飞得快；换来的从自己那一格长大，不被旧的盖着。
#[test]
fn turning_briskly_still_sends_each_picture_home() {
    let mut harness = album();
    let full = pictures(&harness)[0].width;
    harness.change(|app| app.shown = 4);
    for shown in 5..9 {
        for _ in 0..8 {
            harness.frame();
        }
        let before = pictures(&harness)[0].width;
        assert!(before > full * 8 / 10, "快按时八帧就看得清了：{before}");
        harness.change(|app| app.shown = shown);
        harness.frame();
        let drawn = pictures(&harness);
        assert!(
            drawn[shown].width > before * 9 / 10,
            "从大图那里出发：{drawn:?}"
        );
        assert!(drawn[0].width < full / 3, "从小图那里长大：{drawn:?}");
        assert_eq!(middle_of_the_large(&harness), LARGE_COLORS[shown % 2]);
    }
}

/// 来回按：飞回去半路的那张又翻回来，从半路接着长大；小的回到自己那一格，不剩一张接着飞。
#[test]
fn turning_back_halfway_picks_the_picture_up_where_it_is() {
    let mut harness = album();
    harness.change(|app| app.shown = 4);
    for _ in 0..6 {
        harness.frame();
    }
    let halfway = pictures(&harness)[1 + 3];
    assert!(halfway.width > SMALL * 3 / 2, "还在路上：{halfway:?}");
    harness.change(|app| app.shown = 3);
    harness.frame();
    let drawn = pictures(&harness);
    let far = |a: Rect, b: Rect| (a.x - b.x).abs().max((a.width - b.width).abs());
    assert!(
        far(drawn[0], halfway) < halfway.width / 3,
        "{halfway:?} → {:?}",
        drawn[0]
    );
    assert_eq!(drawn[1 + 3].width, SMALL);
    assert_eq!(middle_of_the_large(&harness), LARGE_COLORS[1]);

    // 快到家了才翻回来，也马上看得见。
    harness.change(|app| app.shown = 4);
    for _ in 0..14 {
        harness.frame();
    }
    harness.change(|app| app.shown = 3);
    harness.frame();
    assert_eq!(middle_of_the_large(&harness), LARGE_COLORS[1]);
}

fn middle_of_the_large(harness: &Harness<Album>) -> [u8; 4] {
    let large = pictures(harness)[0];
    harness.pixel(large.x + large.width / 2, large.y + large.height / 2)
}

/// 飞回去的一出发有大图那么大，小图那点像素拉开是糊的：路上画大图的，落下才是自己的。
#[test]
fn the_picture_on_its_way_home_is_as_sharp_as_the_one_that_left() {
    let mut harness = album();
    harness.change(|app| app.shown = 4);
    let center = |harness: &Harness<Album>| {
        let small = pictures(harness)[1 + 3];
        harness.pixel(small.x + small.width / 2, small.y + small.height / 2)
    };
    harness.frame();
    assert_eq!(center(&harness), LARGE_COLORS[1]);
    harness.settle();
    assert_eq!(center(&harness), SMALL_COLOR);
}

/// 大图的文件还没解好：先画着小图的长大，不空着飞，飞到了也还在。
#[test]
fn a_picture_not_decoded_yet_grows_with_what_its_place_showed() {
    let mut harness = album();
    harness.change(|app| {
        app.shown = 4;
        app.decoded = false;
    });
    let mut frames = 0;
    while harness.wants_frame() || frames == 0 {
        harness.frame();
        frames += 1;
        let tree = harness.tree();
        let large = tree.collect(|widget| widget.as_any().is::<ZoomImage>())[0];
        let large = tree.bounds(large);
        let middle = (large.x + large.width / 2, large.y + large.height / 2);
        assert_eq!(
            harness.pixel(middle.0, middle.1),
            SMALL_COLOR,
            "第 {frames} 帧"
        );
    }
    assert!(frames > 10, "只飞了 {frames} 帧");
}
