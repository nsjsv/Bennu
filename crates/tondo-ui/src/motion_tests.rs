//! 条目换位置会动（[`crate::widgets::list`] 的 `motion`）：换顺序后离得近的条目滑到新位置，离得远的、
//! 进来的、出去的淡出淡入（朝它去的、来的那边飘一点），出去的淡完就丢；中途又换了从现在的地方接着走；
//! 列表换成网格时条目从行走到格子，最上面那一项留在原来的高度。每一帧照样核对两条不变量（见
//! [`super::harness`]）。

use std::rc::Rc;

use tondo::{Application, InputEvent, Rect};

use super::harness::Harness;
use crate::widgets::list::cell::Cell;
use crate::widgets::list::glow::Glow;
use crate::{grid, list, text, App, Branch, Element, Fold, Selection, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;
const ROW: f32 = 28.0;
const COUNT: u32 = 200;

struct Shelf {
    /// 第几个是哪个条目，和它的反查表（条目 → 排第几）：排序时建一次，描述时捕获进去。
    order: Rc<Vec<u32>>,
    positions: Rc<Vec<usize>>,
    grid: bool,
    selection: Selection,
    /// 列的是第几批。
    batch: u32,
}

impl Shelf {
    fn new() -> Self {
        let mut shelf = Self {
            order: Rc::new(Vec::new()),
            positions: Rc::new(Vec::new()),
            grid: false,
            selection: Selection::default(),
            batch: 0,
        };
        shelf.arrange((0..COUNT).collect());
        shelf
    }

    fn arrange(&mut self, order: Vec<u32>) {
        let mut positions = vec![0; order.len()];
        for (position, id) in order.iter().enumerate() {
            positions[*id as usize] = position;
        }
        self.order = Rc::new(order);
        self.positions = Rc::new(positions);
    }
}

impl App for Shelf {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let row = |app: &Shelf, index: usize| text(format!("条目 {}", app.order[index])).into();
        let items = match self.grid {
            true => grid(COUNT as usize, (100.0, 60.0), row),
            false => list(COUNT as usize, ROW, row),
        };
        let (order, positions) = (Rc::clone(&self.order), Rc::clone(&self.positions));
        items
            .order(
                move |index| order[index],
                move |id: &u32| positions.get(*id as usize).copied(),
            )
            .selection(self.selection.clone())
            .from_top(self.batch)
            .into()
    }
}

fn shelf() -> Harness<Shelf> {
    let mut harness = Harness::new(Shelf::new(), WIDTH, HEIGHT);
    harness.settle();
    harness
}

/// 各条目的格子按子控件的先后：看得见的按排第几，往外走的在后面。
fn cells(harness: &Harness<Shelf>) -> Vec<Rect> {
    harness.runtime.bounds_of::<Cell<Shelf>>(MAIN_WINDOW)
}

/// 一帧帧画到停，每帧记下 `pick` 挑出来的那一格。
fn track(harness: &mut Harness<Shelf>, pick: impl Fn(&[Rect]) -> Rect) -> Vec<Rect> {
    let mut seen = Vec::new();
    while harness.wants_frame() && seen.len() < 120 {
        harness.frame();
        seen.push(pick(&cells(harness)));
    }
    seen
}

/// 各条目的格子画多浓，顺序同 [`cells`]。
fn opacities(harness: &Harness<Shelf>) -> Vec<f32> {
    harness.runtime.opacities_of::<Cell<Shelf>>(MAIN_WINDOW)
}

/// 淡出淡入时最多、最少走多远（缩放 1）。
const FARTHEST: i32 = 84;
const NEAREST: i32 = 16;

/// 一帧里看得见的格子：（范围、多浓），按子控件的先后。
fn frame_cells(harness: &Harness<Shelf>) -> Vec<(Rect, f32)> {
    cells(harness).into_iter().zip(opacities(harness)).collect()
}

/// 滚下去以后换了一批（重新搜了）：从头看起；两批都有的从屏幕上原来的地方滑过去，不跳。
#[test]
fn a_new_batch_is_read_from_the_top_and_what_stays_slides_there() {
    let mut harness = shelf();
    harness.wheel(100.0, 100.0, 1000.0);
    harness.settle();
    let row = ROW as i32;
    let was = cells(&harness)
        .into_iter()
        .filter(|cell| cell.y >= 2 * row)
        .min_by_key(|cell| cell.y)
        .expect("看得见好几行");
    // 滚到了底。
    let above = COUNT as i32 * row - HEIGHT as i32;
    let kept = ((was.y + above) / row) as u32;
    harness.change(|app| {
        let mut order: Vec<u32> = (0..COUNT).filter(|id| *id != kept).collect();
        order.insert(1, kept);
        app.arrange(order);
        app.batch += 1;
    });
    let path = track(&mut harness, |cells| cells[1]);
    assert!((path[0].y - was.y).abs() < row, "{was:?} → {path:?}");
    assert_eq!(path.last().expect("动了几帧").y, row, "回到顶上，排第二");
}

#[test]
fn reversing_moves_each_item_its_own_way_and_fades_the_screens_one_after_the_other() {
    let mut harness = shelf();
    let visible = cells(&harness).len();
    let bottom = (visible as i32 - 1) * ROW as i32;
    harness.change(|app| app.arrange((0..COUNT).rev().collect()));
    let mut frames = Vec::new();
    while harness.wants_frame() && frames.len() < 120 {
        harness.frame();
        let now = frame_cells(&harness);
        // 旧的一屏淡完了新的才出来：两屏从不同时看得见。
        let drawn = |cells: &[(Rect, f32)]| cells.iter().any(|(_, shown)| *shown > 0.0);
        assert!(
            !(drawn(&now[..visible]) && drawn(&now[visible..])),
            "新旧两屏叠着：{now:?}"
        );
        frames.push(now);
    }
    // 原来的第一个、最后一个（往外走的排在后面）：都往下走、淡掉，越靠上的走得越多，最多三行。
    let leaving: Vec<((Rect, f32), (Rect, f32))> = frames
        .iter()
        .filter(|cells| cells.len() == 2 * visible)
        .map(|cells| (cells[visible], cells[2 * visible - 1]))
        .collect();
    assert!(leaving.len() >= 3, "淡出了好几帧：{leaving:?}");
    for pick in [
        |pair: &((Rect, f32), (Rect, f32))| pair.0,
        |pair: &((Rect, f32), (Rect, f32))| pair.1,
    ] {
        let path: Vec<(Rect, f32)> = leaving.iter().map(pick).collect();
        assert!(
            path.windows(2)
                .all(|pair| pair[1].0.y >= pair[0].0.y && pair[1].1 <= pair[0].1),
            "往下走、越来越淡：{path:?}"
        );
        assert_eq!(path.last().expect("淡出了几帧").1, 0.0);
    }
    let (top, last) = leaving.last().expect("淡出了几帧");
    let (went_top, went_last) = (top.0.y, last.0.y - bottom);
    assert!(
        went_top > went_last && went_top <= FARTHEST && went_last >= NEAREST,
        "第一个走 {went_top}，最后一个走 {went_last}"
    );
    // 新的第一格、最后一格：前一半没出来，后一半从下面各自的地方往上走过来、淡入；第一格（原来在最下面）
    // 来得最远。
    assert_eq!(frames[0][0].1, 0.0, "旧的淡出时新的还没出来");
    let arriving = |slot: usize, target: i32| -> Vec<i32> {
        frames
            .iter()
            .filter(|cells| cells[slot].1 > 0.0)
            .map(|cells| cells[slot].0.y - target)
            .collect()
    };
    let (first, final_row) = (arriving(0, 0), arriving(visible - 1, bottom));
    assert!(first.len() >= 3, "淡入了好几帧：{first:?}");
    assert!(
        first.windows(2).all(|pair| pair[1] <= pair[0] + 1),
        "一路往上：{first:?}"
    );
    assert!(
        first[0] > final_row[0] && first[0] <= FARTHEST,
        "第一格从 {} 来，最后一格从 {} 来",
        first[0],
        final_row[0]
    );
    // 淡入先满，位置再走完：越走越慢的最后那一段只挪位置，不再每帧把淡着的条目整块重画。
    assert!(
        frames
            .iter()
            .any(|cells| cells[0].1 == 1.0 && cells[0].0.y != 0),
        "淡满了还在往上走"
    );
    let settled = frame_cells(&harness);
    assert_eq!(settled.len(), visible, "淡出完的丢掉");
    assert_eq!(
        settled[0],
        (Rect::new(0, 0, settled[0].0.width, ROW as i32), 1.0)
    );
    assert!(!harness.wants_frame());
}

/// 整屏都看得见的倒序（短目录）：每个条目一路滑到自己的新位置，不淡，同时出发、同时到。
#[test]
fn reversing_a_short_list_slides_every_item_to_its_row_together() {
    let mut harness = shelf();
    let visible = cells(&harness).len();
    let mut order: Vec<u32> = (0..COUNT).collect();
    order[..visible].reverse();
    harness.change(|app| app.arrange(order));
    let row = ROW as i32;
    // 第 `slot` 格的条目原来在第 `visible - 1 - slot` 行。
    let home = |slot: usize| (visible - 1 - slot) as i32 * row;
    let mut tracks: Vec<Vec<i32>> = vec![Vec::new(); visible];
    while harness.wants_frame() {
        harness.frame();
        let now = frame_cells(&harness);
        assert_eq!(now.len(), visible, "看得见的都还看得见，没有往外走的");
        for (slot, (rect, shown)) in now.iter().enumerate() {
            assert_eq!(*shown, 1.0, "滑的不淡");
            tracks[slot].push(rect.y);
        }
    }
    for (slot, track) in tracks.iter().enumerate() {
        let (from, to) = (home(slot), slot as i32 * row);
        let toward = (to - from).signum();
        assert!(
            track
                .windows(2)
                .all(|pair| (pair[1] - pair[0]) * toward >= -2),
            "第 {slot} 格一路朝新位置走：{track:?}"
        );
        assert_eq!(*track.last().expect("走了几帧"), to);
    }
    // 要走的（不在正中间那一格的）同一帧出发。
    let started: Vec<Option<usize>> = (0..visible)
        .filter(|slot| home(*slot) != *slot as i32 * row)
        .map(|slot| tracks[slot].iter().position(|y| *y != home(slot)))
        .collect();
    assert!(
        started.windows(2).all(|pair| pair[0] == pair[1]),
        "{started:?}"
    );
}

#[test]
fn an_item_moving_far_slides_all_the_way_through_the_rows_between() {
    let mut harness = shelf();
    let mut order: Vec<u32> = (0..COUNT).collect();
    order.swap(0, 8);
    harness.change(|app| app.arrange(order));
    // 第一格现在是原来第九行的那个：从第九行一路滑到第一行，经过中间几行。
    let row = ROW as i32;
    let seen = track(&mut harness, |cells| cells[0]);
    assert!(
        seen.iter().any(|rect| rect.y > 3 * row && rect.y < 5 * row),
        "{seen:?}"
    );
    assert!(
        seen.windows(2).all(|pair| pair[1].y <= pair[0].y + 2),
        "{seen:?}"
    );
    assert_eq!(seen.last().expect("走了几帧").y, 0);
}

#[test]
fn items_that_stay_in_sight_glide_between_their_rows() {
    let mut harness = shelf();
    // 前两个换个位置：原来第二个滑到第一行，中途在两行之间。
    let mut order: Vec<u32> = (0..COUNT).collect();
    order.swap(0, 1);
    harness.change(|app| app.arrange(order));
    let tops = track(&mut harness, |cells| cells[0]);
    let row = ROW as i32;
    assert!(
        tops.iter().any(|rect| rect.y > 0 && rect.y < row),
        "滑到半路：{tops:?}"
    );
    assert_eq!(tops.last().expect("走了几帧").y, 0);
}

#[test]
fn a_change_midway_carries_on_from_where_the_items_are() {
    let mut harness = shelf();
    let mut order: Vec<u32> = (0..COUNT).collect();
    order.swap(0, 3);
    harness.change(|app| app.arrange(order));
    harness.frames(4);
    let before = cells(&harness)[0];
    // 半路上又换回来：从现在画的地方接着走，不跳回原处再走。
    harness.change(|app| app.arrange((0..COUNT).collect()));
    harness.frame();
    let after = cells(&harness);
    let same = after
        .iter()
        .min_by_key(|rect| (rect.y - before.y).abs())
        .expect("有格子");
    assert!(
        (same.y - before.y).abs() <= ROW as i32,
        "接着走：{before:?} → {same:?}"
    );
    harness.settle();
    assert_eq!(cells(&harness)[3].y, 3 * ROW as i32);
}

#[test]
fn switching_between_list_and_grid_moves_items_without_stretching_them() {
    let mut harness = shelf();
    let row = cells(&harness)[1];
    harness.change(|app| app.grid = true);
    // 第二个条目：从第二行走到第一行第二格。一出发就是格子的大小，只有位置在变：大小跟着插值会把内容挤变形。
    let seen = track(&mut harness, |cells| cells[1]);
    let landed = *seen.last().expect("走了几帧");
    assert!(landed.x > row.x && landed.y < row.y, "{row:?} → {landed:?}");
    assert!(
        seen.iter()
            .all(|rect| (rect.width, rect.height) == (landed.width, landed.height)),
        "一路都是格子的大小：{seen:?}"
    );
    assert!(
        seen.iter()
            .any(|rect| rect.x > row.x && rect.x < landed.x && rect.y > landed.y),
        "走到半路：{seen:?}"
    );
    assert_eq!(cells(&harness)[0].y, 0, "最上面那一项留在原来的高度");
    // 换回列表：留下的、往外走的，一出发都是一行的大小。各走各的，不整块挪像素（只有几个碰巧挪得一样，
    // 挪了别的照样要重画）。
    harness.change(|app| app.grid = false);
    let mut frames = 0;
    while harness.wants_frame() && frames < 120 {
        let damage = harness.frame();
        frames += 1;
        for cell in cells(&harness) {
            assert_eq!(
                (cell.width, cell.height),
                (row.width, row.height),
                "第 {frames} 帧"
            );
        }
        assert_eq!(
            damage.rects(),
            harness.repainted().rects(),
            "第 {frames} 帧挪了像素"
        );
    }
    assert!(frames > 8, "走了好几帧");
}

/// 能展开的一串：展开时子项插在后面。
struct Branches {
    rows: Rc<Vec<u32>>,
    /// 读完了，列着的就是全部。
    complete: bool,
}

impl Branches {
    fn set(&mut self, rows: Vec<u32>) {
        self.rows = Rc::new(rows);
    }
}

impl App for Branches {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let (keys, rows) = (Rc::clone(&self.rows), Rc::clone(&self.rows));
        let list = list(self.rows.len(), ROW, |app: &Branches, index| {
            text(format!("条目 {}", app.rows[index])).into()
        })
        .order(
            move |index| keys[index],
            move |id: &u32| rows.iter().position(|row| row == id),
        );
        match self.complete {
            true => list.complete().into(),
            false => list.into(),
        }
    }
}

#[test]
fn expanding_pushes_the_rows_below_down_and_collapsing_pulls_them_back() {
    let mut harness = Harness::new(
        Branches {
            rows: Rc::new((0..20).collect()),
            complete: false,
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let row = ROW as i32;
    let cells =
        |harness: &Harness<Branches>| harness.runtime.bounds_of::<Cell<Branches>>(MAIN_WINDOW);
    // 第一行下面插进三个：原来第二行滑到第五行，插进来的就在那里。
    harness.change(|app| app.set([0, 100, 101, 102].into_iter().chain(1..20).collect()));
    harness.frame();
    assert_eq!(cells(&harness)[1].y, row, "插进来的就地出现");
    let mut tops = vec![cells(&harness)[4].y];
    while harness.wants_frame() && tops.len() < 120 {
        harness.frame();
        tops.push(cells(&harness)[4].y);
    }
    assert!(tops[0] < 4 * row, "从原来那一行出发：{tops:?}");
    assert!(
        tops.iter().any(|top| *top > row && *top < 4 * row),
        "滑到半路：{tops:?}"
    );
    assert_eq!(*tops.last().expect("走了几帧"), 4 * row);
    // 收起：滑回来。
    harness.change(|app| app.set((0..20).collect()));
    harness.frame();
    assert!(cells(&harness)[1].y > row, "从下面滑回来");
    harness.settle();
    assert_eq!(cells(&harness)[1].y, row);
}

#[test]
fn resizing_and_items_arriving_at_the_end_change_in_place() {
    let mut harness = Harness::new(
        Branches {
            rows: Rc::new((0..5).collect()),
            complete: false,
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let cells =
        |harness: &Harness<Branches>| harness.runtime.bounds_of::<Cell<Branches>>(MAIN_WINDOW);
    // 读目录读到一半：后面多出来的条目就在那里，原来的一帧都不动（滚动条出来那一下不算）。
    harness.change(|app| app.set((0..40).collect()));
    harness.frame();
    let first = cells(&harness);
    harness.settle();
    assert_eq!(cells(&harness), first, "后面多了条目不算换位置");
    // 改了宽度（拖侧栏、窗口变大）：格子跟着就变宽，不慢慢变。
    harness.runtime.configure(
        MAIN_WINDOW,
        tondo::Size {
            width: WIDTH + 100,
            height: HEIGHT,
        },
        1.0,
    );
    harness.resize(WIDTH + 100, HEIGHT);
    harness.frame();
    let first = cells(&harness);
    assert!(first[0].width > WIDTH as i32, "跟着就变宽：{:?}", first[0]);
    harness.settle();
    assert_eq!(cells(&harness), first, "改了宽度不算换位置");
}

/// 列全了以后最后面又来的（复制进来的文件排在最后、空文件夹里放进第一个）是新来的：淡进来，原来的不动。最后一批刚读到、
/// 这才列全的不是。
#[test]
fn what_comes_last_after_everything_is_listed_fades_in() {
    let mut harness = Harness::new(
        Branches {
            rows: Rc::default(),
            complete: false,
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let opacities = |harness: &Harness<Branches>| {
        harness.runtime.opacities_of::<Cell<Branches>>(MAIN_WINDOW)
    };
    let mut arrive = |rows: Vec<u32>, complete| {
        harness.change(|app| {
            app.set(rows);
            app.complete = complete;
        });
        harness.frame();
        let first = opacities(&harness);
        harness.settle();
        assert!(opacities(&harness).iter().all(|opacity| *opacity == 1.0));
        first
    };
    assert_eq!(arrive(vec![0, 1], true), [1.0, 1.0], "最后一批读到了");
    assert_eq!(arrive(vec![0, 1, 2], true), [1.0, 1.0, 0.0]);
    assert_eq!(arrive(Vec::new(), true), []);
    assert_eq!(arrive(vec![3], true), [0.0], "空着的里面来了第一个");
}

/// 换了排列时选中的底色贴着它的条目走：条目一路滑，底色每一帧都从条目的左上角盖起（换成网格时行高、
/// 列宽变了也不先跳走），大小从一行一路变到一格，到了正好盖住条目。
#[test]
fn a_highlight_rides_with_its_item() {
    let mut harness = shelf();
    harness.change(|app| app.selection = Selection::only(9));
    harness.settle();
    let glow = |harness: &Harness<Shelf>| harness.runtime.bounds_of::<Glow>(MAIN_WINDOW)[0];
    let before = cells(&harness)[9];
    harness.change(|app| app.grid = true);
    let mut moved = 0;
    let mut widths = Vec::new();
    while harness.wants_frame() && moved < 120 {
        harness.frame();
        let (item, glow) = (cells(&harness)[9], glow(&harness));
        let close = |a: i32, b: i32| (a - b).abs() <= 1;
        assert!(
            close(item.x, glow.x) && close(item.y, glow.y),
            "条目 {item:?}，底色 {glow:?}"
        );
        widths.push(glow.width);
        moved += usize::from(item != before);
    }
    assert!(moved > 8, "条目走了好几帧");
    let landed = cells(&harness)[9];
    assert_eq!(glow(&harness), landed, "到了正好盖住条目");
    assert!(
        widths
            .iter()
            .any(|width| *width < before.width && *width > landed.width),
        "大小一路变：{widths:?}"
    );
}

/// 展开着的文件夹里有几项；下面还有 `below` 项。
struct Tree {
    inside: u32,
    below: u32,
}

impl App for Tree {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let ids = (0..3).chain(1000..1000 + self.inside);
        let ids: Rc<Vec<u32>> = Rc::new(ids.chain(3..3 + self.below).collect());
        let (keys, positions) = (Rc::clone(&ids), Rc::clone(&ids));
        list(ids.len(), 26.0, |_: &Tree, _| crate::space(10, 10).into())
            .order(
                move |index| keys[index],
                move |id: &u32| positions.iter().position(|other| other == id),
            )
            .outline(
                move |_: &Tree, index| Branch {
                    depth: usize::from(ids[index] >= 1000),
                    fold: Fold::Leaf,
                },
                |_, _| {},
            )
            .striped()
            .into()
    }
}

/// 展开、收起时条目在条纹上面滑：条纹一帧都不动。下面一串条目一起滑的时候也不能连着条纹一起挪像素。
#[test]
fn stripes_hold_still_while_rows_slide_over_them() {
    for (scale, inside, below) in [(1.0, 3, 3), (1.35, 3, 30), (1.35, 300, 8), (1.25, 1, 30)] {
        let mut harness = Harness::new(Tree { inside: 0, below }, WIDTH, HEIGHT);
        let size = tondo::Size {
            width: WIDTH,
            height: HEIGHT,
        };
        harness.runtime.configure(MAIN_WINDOW, size, scale);
        harness.settle();
        let column = |harness: &Harness<Tree>| -> Vec<[u8; 4]> {
            (0..HEIGHT as i32).map(|y| harness.pixel(200, y)).collect()
        };
        // 一直有条目的那几行。
        let always = (f64::from(3 + below) * 26.0 * scale).min(f64::from(HEIGHT)) as usize;
        let still = column(&harness);
        for inside in [inside, 0] {
            harness.change(|app| app.inside = inside);
            let mut frames = 0;
            while harness.wants_frame() && frames < 120 {
                harness.frame();
                frames += 1;
                assert!(
                    column(&harness)[..always] == still[..always],
                    "缩放 {scale}，第 {frames} 帧"
                );
            }
        }
    }
}

/// 展开时条纹的底边跟着最后一行滑下去，收起时跟着滑回来，不一下子全亮、全没。
#[test]
fn stripes_grow_and_shrink_with_the_last_row() {
    let mut harness = Harness::new(
        Tree {
            inside: 0,
            below: 3,
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let blank = harness.pixel(200, HEIGHT as i32 - 2);
    let end = |harness: &Harness<Tree>| {
        (0..HEIGHT as i32)
            .rev()
            .find(|y| harness.pixel(200, *y) != blank)
            .expect("有条纹")
    };
    // 六行、十行的最后一行都有条纹。
    let (short, tall) = (6 * 26 - 1, 10 * 26 - 1);
    assert_eq!(end(&harness), short);
    for (inside, target) in [(4, tall), (0, short)] {
        harness.change(|app| app.inside = inside);
        let mut ends = Vec::new();
        while harness.wants_frame() && ends.len() < 120 {
            harness.frame();
            ends.push(end(&harness));
        }
        assert_eq!(ends.last(), Some(&target));
        let between = ends
            .iter()
            .filter(|end| (short + 5..tall - 5).contains(end));
        assert!(between.count() > 3, "滑过去：{ends:?}");
    }
}

/// 展开、收起像拉抽屉：里面的几行一出发就在，和下面的行一帧帧走得一样远；收起时缩完了才没有。下面没有行的（最后一个
/// 文件夹）、下面的被推出去的（几百项）也一样。
#[test]
fn a_folder_opens_and_shuts_like_a_drawer() {
    for (inside, below) in [(3, 5), (3, 0), (300, 5)] {
        let mut harness = Harness::new(Tree { inside: 0, below }, WIDTH, HEIGHT);
        harness.settle();
        for opening in [true, false] {
            harness.change(|app| app.inside = if opening { inside } else { 0 });
            // 里面的行：缩在上面第三行底下的淡着，全露出来的是满的。
            let mut heights = Vec::new();
            while harness.wants_frame() && heights.len() < 120 {
                harness.frame();
                let cells: Vec<(Rect, f32)> = harness
                    .runtime
                    .bounds_of::<Cell<Tree>>(MAIN_WINDOW)
                    .into_iter()
                    .zip(harness.runtime.opacities_of::<Cell<Tree>>(MAIN_WINDOW))
                    .filter(|(cell, shown)| {
                        *shown >= 1.0 && (3 * 26..HEIGHT as i32).contains(&cell.y)
                    })
                    .collect();
                let mut tops: Vec<i32> = cells.iter().map(|(cell, _)| cell.y).collect();
                tops.sort_unstable();
                // 露着的一行挨着一行，不空、不叠。
                assert!(
                    tops.windows(2)
                        .all(|pair| (pair[1] - pair[0] - 26).abs() <= 1),
                    "{inside} 项、下面 {below} 行，展开 {opening}：{tops:?}"
                );
                heights.push(cells.len());
            }
            let monotone = heights.windows(2).all(|pair| match opening {
                // 满屏时最下面那行一会儿露一点一会儿不露，差一行。
                true => pair[0] <= pair[1] + 1,
                false => pair[0] + 1 >= pair[1],
            });
            assert!(monotone, "一行行出来、一行行回去：{heights:?}");
            let (first, last) = (heights[0], heights[heights.len() - 1]);
            assert!(first.abs_diff(last) >= 3, "不是一下子：{heights:?}");
        }
    }
}

/// 展开、收起到一半又点：里面的行一直躲在文件夹那一行底下，露着的一行挨着一行；下面的接在它们后面。
#[test]
fn a_drawer_turned_back_halfway_never_slides_over_the_rows_above_it() {
    let row = 26;
    for (inside, below) in [(4, 5), (19, 5), (300, 5)] {
        let mut harness = Harness::new(Tree { inside: 0, below }, WIDTH, HEIGHT);
        harness.settle();
        // 展开、收起、展开、收起、展开：每次走几帧就掉头。
        for (turn, frames) in [(true, 6), (false, 5), (true, 3), (false, 9), (true, 120)] {
            harness.change(|app| app.inside = if turn { inside } else { 0 });
            for frame in 0..frames {
                if !harness.wants_frame() {
                    break;
                }
                harness.frame();
                let mut tops: Vec<i32> = harness
                    .runtime
                    .bounds_of::<Cell<Tree>>(MAIN_WINDOW)
                    .into_iter()
                    .zip(harness.runtime.opacities_of::<Cell<Tree>>(MAIN_WINDOW))
                    .filter(|(cell, shown)| *shown > 0.0 && cell.y < HEIGHT as i32)
                    .map(|(cell, _)| cell.y)
                    .collect();
                tops.sort_unstable();
                assert_eq!(tops[..3], [0, row, 2 * row], "上面三行不动");
                // 最上面那一行正从底下出来，淡着，最多压着半行。
                assert!(
                    tops[3..].iter().all(|top| *top >= 2 * row + row / 2),
                    "{inside} 项，展开 {turn}，第 {frame} 帧：{tops:?}"
                );
                assert!(
                    tops[3..]
                        .windows(2)
                        .all(|pair| (pair[1] - pair[0] - row).abs() <= 1),
                    "{inside} 项，展开 {turn}，第 {frame} 帧：{tops:?}"
                );
            }
        }
    }
}

/// 两个文件夹，各自展开着几项。
struct TwoFolders {
    first: u32,
    second: u32,
}

impl App for TwoFolders {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let ids: Rc<Vec<u32>> = Rc::new(
            std::iter::once(0)
                .chain(1000..1000 + self.first)
                .chain([1, 2])
                .chain(2000..2000 + self.second)
                .chain(3..6)
                .collect(),
        );
        let (keys, positions) = (Rc::clone(&ids), Rc::clone(&ids));
        list(ids.len(), 26.0, |_: &TwoFolders, _| {
            crate::space(10, 10).into()
        })
        .order(
            move |index| keys[index],
            move |id: &u32| positions.iter().position(|other| other == id),
        )
        .outline(
            move |_: &TwoFolders, index| Branch {
                depth: usize::from(ids[index] >= 1000),
                fold: Fold::Leaf,
            },
            |_, _| {},
        )
        .into()
    }
}

/// 一个还在展开，又展开、收起上面的另一个：下面那个的几行跟着它的文件夹一起挪，照样从它底下出来，不盖住别的行。
#[test]
fn a_drawer_still_opening_stays_under_its_folder_while_another_moves_it() {
    let row = 26;
    let mut harness = Harness::new(
        TwoFolders {
            first: 0,
            second: 0,
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let turns = [
        (0, 5, 4),
        (3, 5, 4),
        (0, 5, 3),
        (0, 0, 4),
        (3, 0, 2),
        (3, 5, 120),
    ];
    for (first, second, frames) in turns {
        harness.change(|app| (app.first, app.second) = (first, second));
        for frame in 0..frames {
            if !harness.wants_frame() {
                break;
            }
            harness.frame();
            let mut tops: Vec<i32> = harness
                .runtime
                .bounds_of::<Cell<TwoFolders>>(MAIN_WINDOW)
                .into_iter()
                .zip(
                    harness
                        .runtime
                        .opacities_of::<Cell<TwoFolders>>(MAIN_WINDOW),
                )
                .filter(|(cell, shown)| *shown > 0.0 && cell.y < HEIGHT as i32)
                .map(|(cell, _)| cell.y)
                .collect();
            tops.sort_unstable();
            // 从口里出来的那一行淡着，最多压着半行。
            assert!(
                tops.windows(2).all(|pair| pair[1] - pair[0] >= row / 2 - 1),
                "{first}、{second} 项，第 {frame} 帧：{tops:?}"
            );
        }
    }
}

/// 选中刚换、还没画出来，前面的又少了几个（文件夹收起、过滤、删掉）：选中的底色到新的那一格。
#[test]
fn the_selected_block_finds_its_row_when_items_above_go_before_a_frame() {
    let mut harness = shelf();
    harness.change(|app| app.selection = Selection::only(1));
    harness.settle();
    harness.change(|app| app.selection = Selection::only(9));
    // 不画，只重新描述。
    harness.send(InputEvent::PointerLeft);
    harness.change(|app| {
        app.arrange((7..COUNT).chain(0..7).collect());
        app.selection = Selection::only(2);
    });
    harness.settle();
    let selected = harness.runtime.bounds_of::<Glow>(MAIN_WINDOW)[0];
    assert_eq!(selected.y, 2 * ROW as i32);
}

struct Files {
    ids: Vec<u32>,
    animated: bool,
}

impl App for Files {
    fn animations(&self) -> bool {
        self.animated
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let ids = Rc::new(self.ids.clone());
        let (keys, positions) = (Rc::clone(&ids), Rc::clone(&ids));
        list(ids.len(), 26.0, |_: &Files, _| crate::space(10, 10).into())
            .order(
                move |index| keys[index],
                move |id: &u32| positions.iter().position(|other| other == id),
            )
            .outline(
                |_: &Files, _| Branch {
                    depth: 0,
                    fold: Fold::Leaf,
                },
                |_, _| {},
            )
            .complete()
            .into()
    }
}

/// 一起删掉中间隔着一个的两个文件，还没画下一帧列表又变了一次：第一次变化把两行都拿掉了，第二次看着像收起了
/// 一段，不能再去要已经拿掉的那一行。
#[test]
fn rows_removed_by_two_changes_within_one_frame_leave_quietly() {
    for animated in [true, false] {
        for then in [vec![1, 2], vec![0, 1], vec![0], Vec::new()] {
            let ids = vec![0, 1, 2];
            let mut harness = Harness::new(Files { ids, animated }, WIDTH, HEIGHT);
            harness.settle();
            for ids in [vec![1], then.clone()] {
                harness.change(|app| app.ids = ids);
                // 来了输入就重新描述，不排版。
                harness.send(InputEvent::PointerMoved { x: 300.0, y: 290.0 });
            }
            harness.settle();
            let cells = harness.runtime.bounds_of::<Cell<Files>>(MAIN_WINDOW);
            assert_eq!(
                cells.len(),
                then.len(),
                "animated {animated}, then {then:?}"
            );
        }
    }
    tondo::set_reduced_motion(false);
}

/// 倒序，光标那一项去了最底下：跟着它直接到底，原来看得见的那几行就在原地换了次序，一直看得见，不先淡没了再回来。
#[test]
fn rows_around_a_cursor_sent_far_away_never_vanish() {
    let mut harness = shelf();
    harness.change(|app| app.selection = Selection::only(3));
    harness.settle();
    harness.change(|app| {
        app.arrange((0..COUNT).rev().collect());
        app.selection = Selection::only(COUNT as usize - 4);
    });
    while harness.wants_frame() {
        harness.frame();
        let cells = frame_cells(&harness);
        let in_view = |cell: &&(Rect, f32)| cell.0.bottom() > 0 && cell.0.y < HEIGHT as i32;
        let shown: f32 = cells.iter().filter(in_view).map(|(_, shown)| shown).sum();
        assert!(shown >= 8.0, "看得见的只剩 {shown} 行：{cells:?}");
    }
}
