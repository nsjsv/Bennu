//! 窗口的悬停底（[`crate::glow`]）：侧栏那一块跟着指针在项之间滑，指针走了回到选中的那一项；指针到了侧栏外面，
//! 从它分出一块——挨着的滑过去，远的伸出一截再整块滑过去、路上一直是实心的；指针走了停一下再回去合上。自己有底色的
//! 控件被它包着。每一帧照样核对按区域画的和整窗重画的一样（见 [`super::harness`]），悬停底走过、滚动区挪
//! 像素时都不留残影。

use tondo::{Application, Axis, InputEvent, Rect, ScrollDelta};

use super::harness::Harness;
use crate::{
    column, container, fill, item, nav, nav_sizes, row, scroll, select, switch, text, App, Corner,
    Element, Icon, Item, Select, Tone, WindowId, MAIN_WINDOW,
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

/// 侧栏第 `index` 项。
fn side_item(index: usize) -> Rect {
    let (top, row) = (nav_sizes::TOP as i32, nav_sizes::ROW_HEIGHT as i32);
    let step = row + nav_sizes::ROW_GAP as i32;
    Rect::new(0, top + step * index as i32, 200, row)
}

/// 右边那一列里指针 `(x, y)` 下面那一行垫悬停底的样子：整行上下各缩进一像素。
fn row_spot(harness: &Harness<Desk>, pointer: (f64, f64)) -> Rect {
    row_under(harness, pointer).expect("指针下面有一行")
}

/// 同上，指针在行之间的缝上是 `None`。
fn row_under(harness: &Harness<Desk>, (x, y): (f64, f64)) -> Option<Rect> {
    let row = harness
        .runtime
        .bounds_of::<Item<Desk>>(MAIN_WINDOW)
        .into_iter()
        .find(|row| row.contains(x, y))?;
    Some(spot_of(row))
}

fn spot_of(row: Rect) -> Rect {
    Rect::new(row.x, row.y + 1, row.width, row.height - 2)
}

/// 触控板在 `pointer` 那里往下拖 `pixels`：页面跟手一下挪这么多，不滑。
fn drag_page(harness: &mut Harness<Desk>, pointer: (f64, f64), pixels: f64) {
    harness.send(InputEvent::Scroll {
        x: pointer.0,
        y: pointer.1,
        axis: Axis::Vertical,
        delta: ScrollDelta::Pixels(pixels),
    });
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

/// 路上一直是一整块：不缩成一小滴（太淡，看着像中间空了一下），至少有侧栏一项的一半高。
fn solid_all_the_way(seen: &[Rect]) -> bool {
    let half = nav_sizes::ROW_HEIGHT as i32 / 2;
    seen.iter().all(|rect| rect.width.min(rect.height) >= half)
}

#[test]
fn the_sidebar_block_follows_the_pointer_and_goes_back_to_the_chosen_item() {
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
    // 指针走到侧栏底下的空白上：停一会儿，滑回选中的那一项（2026-12-16 用户：「应该回到点击的那个栏」）。
    harness.point_at(None, 100.0, 400.0);
    let back = frames_until_still(&mut harness);
    assert!(
        back.iter()
            .filter_map(|[park, _]| *park)
            .any(|rect| rect.y > side_item(0).y && rect.y < side_item(3).y),
        "滑回去：{back:?}"
    );
    assert_eq!(park(&harness), Some(side_item(0)));
    assert_eq!(roam(&harness), None);
    // 点了另一项：那一项是选中的，指针走了回到它那里。
    harness.click(100.0, center(side_item(4)).1);
    harness.point_at(None, 100.0, 400.0);
    frames_until_still(&mut harness);
    assert_eq!(park(&harness), Some(side_item(4)));
}

/// 指针从侧栏一项挪到另一项，路上划过两项之间的缝：不先回选中的那一项再出来。
#[test]
fn crossing_the_gap_between_sidebar_items_does_not_send_it_home() {
    let mut harness = desk(true);
    harness.point_at(None, 100.0, center(side_item(3)).1);
    frames_until_still(&mut harness);
    harness.point_at(None, 100.0, f64::from(side_item(3).bottom()) + 1.0);
    harness.frames(5);
    harness.point_at(None, 100.0, center(side_item(4)).1);
    let seen = frames_until_still(&mut harness);
    assert!(
        seen.iter()
            .filter_map(|[park, _]| *park)
            .all(|rect| rect.y >= side_item(3).y),
        "没往选中的那一项去：{seen:?}"
    );
    assert_eq!(park(&harness), Some(side_item(4)));
}

/// 从没选中的一项出门到右边：跑出去的那一块从指针离开的那一项分出来，侧栏那一块回到选中的那一项；指针走了，
/// 跑出去的那一块也回到选中的那一项合上。
#[test]
fn leaving_from_another_item_splits_off_there_and_both_end_on_the_chosen_one() {
    let mut harness = desk(true);
    harness.point_at(None, 100.0, center(side_item(3)).1);
    frames_until_still(&mut harness);
    let pointer = (420.0, 330.0);
    let target = row_spot(&harness, pointer);
    harness.point_at(None, pointer.0, pointer.1);
    let out = frames_until_still(&mut harness);
    let first = out
        .first()
        .and_then(|[_, roam]| *roam)
        .expect("一出门就看得见");
    assert!(first.intersects(side_item(3)), "从第 3 项分出来：{out:?}");
    assert_eq!(out.last(), Some(&[Some(side_item(0)), Some(target)]));
    harness.point_at(None, 420.0, 1000.0);
    let back = frames_until_still(&mut harness);
    assert_eq!(back.last(), Some(&[Some(side_item(0)), None]));
}

#[test]
fn a_far_row_splits_off_the_sidebar_block_and_it_slides_back() {
    let mut harness = desk(true);
    // 指针在选中的那一项上：侧栏那一块出门以后不动。
    harness.click(100.0, center(side_item(2)).1);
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

/// 少动画时去远处、回来都不在半路露面：要么在原处，要么已经到了。
#[test]
fn with_reduced_motion_it_is_never_seen_on_the_way() {
    let mut harness = desk(true);
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    harness.click(100.0, center(side_item(2)).1);
    frames_until_still(&mut harness);
    let home = Some(side_item(2));
    let pointer = (420.0, 330.0);
    let target = Some(row_spot(&harness, pointer));
    harness.point_at(None, pointer.0, pointer.1);
    let out = frames_until_still(&mut harness);
    assert!(out.iter().all(|seen| *seen == [home, target]), "{out:?}");
    // 走了以后先停在原处等一会儿，再一下子合上。
    harness.point_at(None, 420.0, 1000.0);
    let back = frames_until_still(&mut harness);
    assert!(
        (back.iter()).all(|seen| *seen == [home, target] || *seen == [home, None]),
        "{back:?}"
    );
    assert_eq!(back.last(), Some(&[home, None]));
    tondo::set_reduced_motion(false);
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

/// 指针不动、滚轮滚过好几行：每一帧都垫在指针下面那一行上，换了一行直接到，不在后面追着滑、垫在两行中间
/// （2026-12-14 用户：「鼠标放在一个地方，控件被框选后，滚动画面高亮会错位」）。
#[test]
fn it_stays_on_the_row_under_the_pointer_while_the_page_scrolls() {
    let mut harness = desk(true);
    let pointer = (420.0, 200.0);
    harness.point_at(None, pointer.0, pointer.1);
    frames_until_still(&mut harness);
    assert_eq!(roam(&harness), Some(row_spot(&harness, pointer)));
    harness.wheel(pointer.0, pointer.1, 3.0);
    let mut rows = Vec::new();
    while harness.wants_frame() && rows.len() < 240 {
        harness.frame();
        let Some(row) = row_under(&harness, pointer) else {
            continue;
        };
        assert_eq!(roam(&harness), Some(row), "第 {} 帧", rows.len());
        if rows.last() != Some(&row.y) {
            rows.push(row.y);
        }
    }
    assert!(rows.len() > 3, "滚过了好几行：{rows:?}");
}

/// 从一行滑到下一行的路上页面滚了：连路上的一起挪，相对那一行和不滚时走得一样，不追着它。
#[test]
fn a_scroll_mid_slide_carries_the_slide_along() {
    let slide = |scrolled: bool| {
        let mut harness = desk(true);
        let rows = harness.runtime.bounds_of::<Item<Desk>>(MAIN_WINDOW);
        let (from, to) = (rows[3], rows[4]);
        harness.point_at(None, 420.0, center(from).1);
        frames_until_still(&mut harness);
        // 指在下一行靠上的地方：页面往上挪 12 像素以后还在这一行上。
        let pointer = (420.0, f64::from(to.y + 8));
        harness.point_at(None, pointer.0, pointer.1);
        harness.frames(3);
        if scrolled {
            drag_page(&mut harness, pointer, 12.0);
        }
        let mut seen = Vec::new();
        while harness.wants_frame() && seen.len() < 240 {
            harness.frame();
            let row = harness.runtime.bounds_of::<Item<Desk>>(MAIN_WINDOW)[4];
            let roam = roam(&harness).expect("在外面");
            seen.push((roam.y - row.y, roam.bottom() - row.y));
        }
        let row = harness.runtime.bounds_of::<Item<Desk>>(MAIN_WINDOW)[4];
        assert_eq!(roam(&harness), Some(spot_of(row)));
        seen
    };
    let (still, scrolled) = (slide(false), slide(true));
    assert!(
        still
            .iter()
            .zip(&scrolled)
            .all(|(a, b)| (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1),
        "不滚：{still:?}\n滚了：{scrolled:?}"
    );
}

/// 垫着的那一行一帧挪了一大截（触控板一下拖了 30 像素）：那一帧就整块在新的位置上。只画在它四周那一圈里
/// 按这一帧它在哪算，不落后一帧把挪过去的那块裁掉。
#[test]
fn a_big_jump_of_the_page_carries_it_whole_in_the_same_frame() {
    let mut harness = desk(true);
    let row = harness.runtime.bounds_of::<Item<Desk>>(MAIN_WINDOW)[4];
    let pointer = (420.0, f64::from(row.y + 4));
    harness.point_at(None, pointer.0, pointer.1);
    frames_until_still(&mut harness);
    let before = roam(&harness).expect("垫着那一行");
    drag_page(&mut harness, pointer, 30.0);
    harness.frame();
    let after = roam(&harness).expect("还垫着那一行");
    assert_eq!(after, before.translate(0, -30));
    let clip = harness.runtime.glow_clip(MAIN_WINDOW).expect("在外面");
    assert!(clip.contains_rect(after), "{after:?} 被裁在 {clip:?} 外面");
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

/// 从侧栏飞到远处一个自己有底色的控件（下拉框）：到的时候不一下裁掉大半块。整块缩进目标四周那一圈里以后才只画在
/// 那一圈里（之后冲过头的才裁），还比目标大的那几帧照整个窗口画（2026-12-14 用户：「前一秒还是完整的，后一帧就被
/// 遮住了好多」）。
#[test]
fn arriving_at_a_far_control_is_not_cut_short() {
    let mut harness = desk(true);
    harness.point_at(None, 100.0, center(side_item(2)).1);
    frames_until_still(&mut harness);
    let field = harness.runtime.bounds_of::<Select<Desk>>(MAIN_WINDOW)[0];
    harness.point_at(None, center(field).0, center(field).1);
    let window = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
    let mut clipped_before = false;
    let mut frames = 0;
    while harness.wants_frame() && frames < 240 {
        harness.frame();
        frames += 1;
        let (Some(roam), Some(clip)) = (
            harness.runtime.glow_rects(MAIN_WINDOW)[1],
            harness.runtime.glow_clip(MAIN_WINDOW),
        ) else {
            continue;
        };
        let clipped = clip != window;
        // 开始裁的那一帧整块已经缩到目标四周那一圈里（包着下拉框的那一圈外面 7、冲过头的余地 10）：裁掉的只有
        // 冲过头的那一点和露不出来的地方（侧栏上），不是大半块。
        let room = field.inset(-(7 + 10));
        if clipped && !clipped_before {
            assert!(
                room.contains_rect(roam),
                "开始裁的那一帧整块已经缩进来了：{roam:?} 不在 {room:?} 里"
            );
        }
        clipped_before = clipped;
    }
    assert!(clipped_before, "到了以后只画在目标四周那一圈里");
}

/// 指针从一个控件挪出去、在空白上一直挪着：悬停底停在那个控件上等，挪到下一个控件时直接从这里滑过去，不先飞回侧栏
/// 再出来；指针停在空白上才回去（2026-12-14 用户：「不然鼠标移动的时候悬浮总是飞回去又回来了」）。
#[test]
fn it_waits_while_the_pointer_crosses_blank_space() {
    let mut harness = desk(true);
    let toggle = harness
        .runtime
        .bounds_of::<crate::Choice<Desk>>(MAIN_WINDOW)[0];
    let field = harness.runtime.bounds_of::<Select<Desk>>(MAIN_WINDOW)[0];
    harness.point_at(None, center(toggle).0, center(toggle).1);
    frames_until_still(&mut harness);
    let ring = roam(&harness).expect("包着开关");
    // 在开关右边的空白上来回挪 0.6 秒（每 50 毫秒挪一下），比停下以后等的久得多。
    let y = center(toggle).1;
    for step in 0..12 {
        let x = f64::from(toggle.right() + 20 + 15 * (step % 6));
        harness.point_at(None, x, y);
        harness.frames(3);
        assert_eq!(roam(&harness), Some(ring), "挪着的时候停在开关上等");
    }
    // 挪到下拉框上：从开关那里滑过去，路上不回侧栏。
    harness.point_at(None, center(field).0, center(field).1);
    let seen = frames_until_still(&mut harness);
    assert!(
        seen.iter().all(|[_, roam]| roam.is_some()),
        "一直在外面：{seen:?}"
    );
    assert_eq!(roam(&harness), Some(field.inset(-7)));
    // 停在空白上：等一下就回去。
    harness.point_at(None, f64::from(field.right() + 40), center(field).1);
    let back = frames_until_still(&mut harness);
    assert_eq!(back.last(), Some(&[Some(side_item(0)), None]), "{back:?}");
}

/// 一行里有个圆头像（自己有底色的圆）。
struct Badge;

impl App for Badge {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let avatar = container(text(""))
            .background(Tone::High)
            .corner(Corner::Round)
            .width(60.0)
            .height(60.0);
        item(container(avatar).padding(20.0).width(fill()))
            .on_press(|_: &mut Badge| {})
            .into()
    }
}

/// 悬停底在圆头像上只画在圆里面：圆外面、头像那一块的角上和头像旁边一样深，不多盖一层变成方的。
#[test]
fn the_glow_over_a_round_badge_stays_inside_the_circle() {
    let mut harness = Harness::new(Badge, 200, 100);
    harness.settle();
    let plain = (harness.pixel(22, 22), harness.pixel(10, 50));
    harness.point_at(None, 50.0, 50.0);
    harness.settle();
    let (corner, beside, middle) = (
        harness.pixel(22, 22),
        harness.pixel(10, 50),
        harness.pixel(50, 50),
    );
    assert_ne!(beside, plain.1, "悬停底出来了");
    assert_eq!(corner, beside, "圆外面的角上和旁边一样：只盖了一层");
    assert_ne!(middle, corner, "圆里面是头像的底色");
    assert_eq!(plain.0, plain.1, "没悬停时角上也是窗口的底");
}
