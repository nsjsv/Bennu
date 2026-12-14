//! 窗口的悬停底（[`crate::glow`]）：侧栏那一块跟着指针在项之间滑、停在最后经过的那一项上；指针到了侧栏外面，
//! 从它分出一块——挨着的滑过去，远的伸出一截再整块滑过去、路上一直是实心的；指针走了停一下再回去合上。自己有底色的
//! 控件被它包着。每一帧照样核对按区域画的和整窗重画的一样（见 [`super::harness`]），悬停底走过、滚动区挪
//! 像素时都不留残影。

use tondo::Rect;

use super::harness::Harness;
use crate::{
    column, container, fill, item, nav, row, scroll, select, switch, text, App, Element, Icon,
    Item, Select, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 420;

/// 左边六项的侧栏（可以没有），右边一列能点的行，长了能滚；最上面一个开关、一个下拉框。
struct Desk {
    sidebar: bool,
    place: usize,
    on: bool,
}

impl App for Desk {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut rows: Vec<Element<Self>> = vec![
            switch("开关", self.on)
                .on_toggle(|app: &mut Desk, on| app.on = on)
                .width(200.0)
                .into(),
            select(["甲", "乙"], 0)
                .on_select(|_: &mut Desk, _| {})
                .width(200.0)
                .into(),
        ];
        rows.extend((0..30).map(|index| {
            item(
                container(text(format!("行 {index}")))
                    .width(fill())
                    .height(40.0),
            )
            .on_press(|_: &mut Desk| {})
            .into()
        }));
        let page = scroll(column(rows).gap(2.0));
        if !self.sidebar {
            return page.into();
        }
        let entries = (0..6).map(|index| (format!("第 {index} 项"), Icon::Home, index));
        let side = nav(self.place)
            .section("", entries)
            .on_select(|app: &mut Desk, place| app.place = place)
            .width(200.0);
        row![side, page].into()
    }
}

fn desk(sidebar: bool) -> Harness<Desk> {
    let mut harness = Harness::new(
        Desk {
            sidebar,
            place: 0,
            on: false,
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness
}

/// 侧栏那一块、跑出去的那一块现在画在哪。
fn park(harness: &Harness<Desk>) -> Option<Rect> {
    harness.runtime.glow_rects(MAIN_WINDOW)[0]
}

fn roam(harness: &Harness<Desk>) -> Option<Rect> {
    harness.runtime.glow_rects(MAIN_WINDOW)[1]
}

/// 侧栏第 `index` 项：顶上空 4，每项 40 高、隔 2。
fn side_item(index: usize) -> Rect {
    Rect::new(0, 4 + 42 * index as i32, 200, 40)
}

/// 右边那一列里指针 `(x, y)` 下面那一行垫悬停底的样子：整行上下各缩进一像素。
fn row_spot(harness: &Harness<Desk>, (x, y): (f64, f64)) -> Rect {
    let row = harness
        .runtime
        .bounds_of::<Item<Desk>>(MAIN_WINDOW)
        .into_iter()
        .find(|row| row.contains(x, y))
        .expect("指针下面有一行");
    Rect::new(row.x, row.y + 1, row.width, row.height - 2)
}

fn center(rect: Rect) -> (f64, f64) {
    (
        f64::from(rect.x + rect.width / 2),
        f64::from(rect.y + rect.height / 2),
    )
}

/// 推到停下，记下每一帧两块画在哪。
fn frames_until_still(harness: &mut Harness<Desk>) -> Vec<[Option<Rect>; 2]> {
    let mut seen = Vec::new();
    for _ in 0..240 {
        if !harness.wants_frame() {
            break;
        }
        harness.frame();
        seen.push(harness.runtime.glow_rects(MAIN_WINDOW));
    }
    seen
}

/// 路上一直是一整块：不缩成一小滴（太淡，看着像中间空了一下）。
fn solid_all_the_way(seen: &[Rect]) -> bool {
    seen.iter().all(|rect| rect.width.min(rect.height) >= 18)
}

#[test]
fn the_sidebar_block_follows_the_pointer_and_stays_on_the_last_item() {
    let mut harness = desk(true);
    assert_eq!(
        park(&harness),
        Some(side_item(0)),
        "还没进过侧栏：停在选中的那一项上"
    );
    assert_eq!(roam(&harness), None);
    harness.point_at(None, 100.0, center(side_item(3)).1);
    let seen = frames_until_still(&mut harness);
    assert!(
        seen.iter().all(|[_, roam]| roam.is_none()),
        "侧栏里只有它一块：{seen:?}"
    );
    assert!(
        seen.iter()
            .filter_map(|[park, _]| *park)
            .any(|rect| rect.y > side_item(0).y && rect.y < side_item(3).y),
        "滑过去：{seen:?}"
    );
    assert_eq!(park(&harness), Some(side_item(3)));
    // 指针走了：停在最后经过的那一项上，一直看得见。
    harness.point_at(None, 100.0, 400.0);
    frames_until_still(&mut harness);
    assert_eq!(park(&harness), Some(side_item(3)));
    assert_eq!(roam(&harness), None);
}

#[test]
fn a_far_row_splits_off_the_sidebar_block_and_it_slides_back() {
    let mut harness = desk(true);
    harness.point_at(None, 100.0, center(side_item(2)).1);
    frames_until_still(&mut harness);
    let home = side_item(2);
    let pointer = (420.0, 330.0);
    let target = row_spot(&harness, pointer);
    harness.point_at(None, pointer.0, pointer.1);
    // 路上一直是实心的一整块：边走边长大时中间不空出一块。
    let mut seen = Vec::new();
    while harness.wants_frame() && seen.len() < 240 {
        harness.frame();
        seen.push(harness.runtime.glow_rects(MAIN_WINDOW));
        assert_eq!(harness.runtime.glow_ring(MAIN_WINDOW), None, "{seen:?}");
    }
    assert!(
        seen.iter().all(|[park, _]| *park == Some(home)),
        "侧栏那一块不动"
    );
    let out: Vec<Rect> = seen.iter().filter_map(|[_, roam]| *roam).collect();
    assert_eq!(out.len(), seen.len(), "一出门就一直看得见：{seen:?}");
    assert_eq!(out.last(), Some(&target));
    // 先从侧栏那一块朝右伸出细一点的一截（还连着它），之后整块滑过去。
    let tongue = out.iter().position(|rect| {
        rect.intersects(home) && rect.right() > home.right() && rect.height < home.height
    });
    let away = out.iter().position(|rect| !rect.intersects(home));
    assert!(
        matches!((tongue, away), (Some(tongue), Some(away)) if tongue < away),
        "{out:?}"
    );
    assert!(solid_all_the_way(&out), "{out:?}");
    // 走了：整块滑回去，合进侧栏那一块。
    harness.point_at(None, 420.0, 1000.0);
    let back = frames_until_still(&mut harness);
    let moving: Vec<Rect> = back.iter().filter_map(|[_, roam]| *roam).collect();
    assert!(solid_all_the_way(&moving), "{back:?}");
    assert!(
        moving
            .iter()
            .any(|rect| !rect.intersects(home) && !rect.intersects(target)),
        "从半路滑回去：{back:?}"
    );
    assert_eq!(back.last(), Some(&[Some(home), None]));
}

#[test]
fn back_in_the_sidebar_it_comes_home_at_once() {
    let mut harness = desk(true);
    let pointer = (420.0, 300.0);
    harness.point_at(None, pointer.0, pointer.1);
    frames_until_still(&mut harness);
    assert_eq!(roam(&harness), Some(row_spot(&harness, pointer)));
    harness.point_at(None, 100.0, center(side_item(4)).1);
    let seen = frames_until_still(&mut harness);
    assert_eq!(seen.last(), Some(&[Some(side_item(4)), None]), "{seen:?}");
}

#[test]
fn neighbouring_rows_hand_it_over_by_sliding() {
    let mut harness = desk(true);
    let first = (420.0, 200.0);
    harness.point_at(None, first.0, first.1);
    frames_until_still(&mut harness);
    let from = row_spot(&harness, first);
    let next = (420.0, 200.0 + 42.0);
    let to = row_spot(&harness, next);
    harness.point_at(None, next.0, next.1);
    let seen: Vec<Rect> = frames_until_still(&mut harness)
        .into_iter()
        .filter_map(|[_, roam]| roam)
        .collect();
    assert_eq!(seen.last(), Some(&to));
    assert!(
        seen.iter()
            .all(|rect| rect.width >= from.width - 2 && rect.y >= from.y - 8),
        "滑过去，不缩成一滴：{seen:?}"
    );
}

#[test]
fn it_stays_on_the_row_under_the_pointer_while_the_page_scrolls() {
    let mut harness = desk(true);
    let pointer = (420.0, 150.0);
    harness.point_at(None, pointer.0, pointer.1);
    frames_until_still(&mut harness);
    assert_eq!(roam(&harness), Some(row_spot(&harness, pointer)));
    harness.wheel(pointer.0, pointer.1, 1.0);
    frames_until_still(&mut harness);
    assert_eq!(roam(&harness), Some(row_spot(&harness, pointer)));
}

#[test]
fn controls_with_their_own_fill_are_ringed_and_rows_are_filled() {
    let mut harness = desk(false);
    let field = harness.runtime.bounds_of::<Select<Desk>>(MAIN_WINDOW)[0];
    harness.point_at(None, center(field).0, center(field).1);
    frames_until_still(&mut harness);
    assert_eq!(roam(&harness), Some(field.inset(-7)), "四周大出一圈");
    // 是隔开 3 像素的一圈：中间露出底色，不和控件连成一块、像控件变大了。
    assert_eq!(harness.runtime.glow_ring(MAIN_WINDOW), Some(4.0));
    // 整行垫满。
    let pointer = (300.0, 200.0);
    harness.point_at(None, pointer.0, pointer.1);
    frames_until_still(&mut harness);
    assert_eq!(roam(&harness), Some(row_spot(&harness, pointer)));
    assert_eq!(harness.runtime.glow_ring(MAIN_WINDOW), None);
}

#[test]
fn without_a_sidebar_it_fades_in_and_out_where_it_is() {
    let mut harness = desk(false);
    let pointer = (300.0, 200.0);
    let spot = row_spot(&harness, pointer);
    harness.point_at(None, pointer.0, pointer.1);
    let seen = frames_until_still(&mut harness);
    assert!(
        seen.iter()
            .all(|[park, roam]| park.is_none() && roam.is_none_or(|rect| rect == spot)),
        "就地淡入，不从别处来：{seen:?}"
    );
    assert_eq!(roam(&harness), Some(spot));
    harness.point_at(None, 300.0, 1000.0);
    let seen = frames_until_still(&mut harness);
    assert!(
        seen.iter()
            .all(|[_, roam]| roam.is_none_or(|rect| rect == spot)),
        "原地淡出，不挪：{seen:?}"
    );
    assert_eq!(seen.last(), Some(&[None, None]));
}
