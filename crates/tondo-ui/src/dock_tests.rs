//! 停靠栏：各格先拿最小的高、剩下的按份额分，栏矮了平分；拖缝报上面那格在两格剩下的高里占几成；点标签换过去；
//! 拖面板头叠进别的格、拖到格的上下边另起一格，放回原处不算；点 × 关面板。每一帧照样核对两条不变量（见
//! [`super::harness`]）。

use tondo::{InputEvent, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::landing_area::LandingMark;
use crate::{container, dock, fill, space, App, DockDrop, Element, Tone, WindowId};

const WIDTH: u32 = 300;

struct Panels {
    /// 每格：叠着的面板、显示着第几个、份额。
    cells: Vec<(Vec<&'static str>, usize, f32)>,
    /// 能改布局（能拖、能关）。
    unlocked: bool,
    selected: Vec<&'static str>,
    closed: Vec<&'static str>,
    moved: Vec<(&'static str, DockDrop)>,
    splits: Vec<(usize, f32)>,
    kept: Vec<(usize, f32)>,
}

impl Panels {
    fn cell_of(&self, panel: &str) -> usize {
        self.cells
            .iter()
            .position(|(tabs, _, _)| tabs.contains(&panel))
            .expect("拖的是栏里的面板")
    }

    /// 放下去布局会不会变：叠回自己那格不变；自己独占一格时放回紧挨着它的两条缝也不变。
    fn changes(&self, panel: &str, target: DockDrop) -> bool {
        let from = self.cell_of(panel);
        let alone = self.cells[from].0.len() == 1;
        match target {
            DockDrop::Join(index) => index != from,
            DockDrop::Gap(position) => !(alone && (position == from || position == from + 1)),
        }
    }
}

impl App for Panels {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut panels = dock();
        for (tabs, active, portion) in &self.cells {
            let content = container(space(0, 0))
                .background(Tone::Raised)
                .width(fill())
                .height(fill());
            panels = panels.cell(
                tabs.iter().map(|tab| (*tab, *tab)),
                tabs[*active],
                *portion,
                content,
            );
        }
        let panels = panels
            .on_select(|app: &mut Panels, panel| app.selected.push(panel))
            .on_resize(|app: &mut Panels, upper, share| {
                let total = app.cells[upper].2 + app.cells[upper + 1].2;
                app.cells[upper].2 = total * share;
                app.cells[upper + 1].2 = total * (1.0 - share);
                app.splits.push((upper, share));
            })
            .on_resized(|app: &mut Panels, upper, share| app.kept.push((upper, share)));
        match self.unlocked {
            true => panels
                .on_close(|app: &mut Panels, panel| app.closed.push(panel))
                .on_move(
                    |app: &Panels, panel, target| app.changes(panel, target),
                    |app: &mut Panels, panel, target| app.moved.push((panel, target)),
                )
                .into(),
            false => panels.into(),
        }
    }
}

fn panels(cells: &[&[&'static str]], unlocked: bool, height: u32) -> Harness<Panels> {
    let mut harness = Harness::new(
        Panels {
            cells: cells.iter().map(|tabs| (tabs.to_vec(), 0, 1.0)).collect(),
            unlocked,
            selected: Vec::new(),
            closed: Vec::new(),
            moved: Vec::new(),
            splits: Vec::new(),
            kept: Vec::new(),
        },
        WIDTH,
        height,
    );
    harness.settle();
    harness
}

fn press(harness: &mut Harness<Panels>, x: f64, y: f64) {
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
}

fn drag(harness: &mut Harness<Panels>, x: f64, y: f64) {
    harness.send(InputEvent::PointerMoved { x, y });
    harness.settle();
}

fn release(harness: &mut Harness<Panels>, x: f64, y: f64) {
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.settle();
}

/// 亮着的落点在哪。
fn landing(harness: &Harness<Panels>) -> Rect {
    let tree = harness.tree();
    let mark = tree.collect(|widget| widget.as_any().is::<LandingMark>())[0];
    tree.bounds(mark)
}

#[test]
fn cells_take_their_least_height_and_share_the_rest_by_portion() {
    let mut harness = panels(&[&["上"], &["下"]], false, 600);
    harness.change(|app| {
        app.cells[0].2 = 1.0;
        app.cells[1].2 = 3.0;
    });
    harness.settle();
    // 不能改布局、只有一个面板：没有头。600 去掉 1 的缝，各拿 80 以后剩 439，按 1:3 分。
    assert_eq!(harness.bounds_at(150.0, 10.0), Rect::new(0, 0, 300, 190));
    assert_eq!(harness.bounds_at(150.0, 400.0), Rect::new(0, 191, 300, 409));
}

#[test]
fn a_dock_too_short_for_every_least_height_splits_evenly_and_its_seam_stays_put() {
    let mut harness = panels(&[&["上"], &["下"]], false, 150);
    assert_eq!(harness.bounds_at(150.0, 10.0), Rect::new(0, 0, 300, 75));
    assert_eq!(harness.bounds_at(150.0, 140.0), Rect::new(0, 76, 300, 74));
    press(&mut harness, 150.0, 75.0);
    drag(&mut harness, 150.0, 120.0);
    release(&mut harness, 150.0, 120.0);
    assert!(
        harness.runtime.app().splits.is_empty(),
        "两格都只剩最小的，拖不动"
    );
}

#[test]
fn dragging_the_seam_reports_the_upper_cells_share_of_what_is_left() {
    let mut harness = panels(&[&["上"], &["下"]], false, 600);
    // 各 80 以后剩 439，平分：上面那格 299.5 取整 300，缝在 300。
    assert_eq!(harness.bounds_at(150.0, 10.0).height, 300);
    press(&mut harness, 150.0, 300.0);
    drag(&mut harness, 150.0, 350.0);
    let (upper, share) = harness.runtime.app().splits[0];
    assert_eq!(upper, 0);
    assert!(
        (share - 270.0 / 439.0).abs() < 1e-4,
        "上面那格 350 高：{share}"
    );
    assert_eq!(harness.bounds_at(150.0, 10.0).height, 350, "跟着指针");
    // 拖过头：下面那格只剩最小的。
    drag(&mut harness, 150.0, 700.0);
    release(&mut harness, 150.0, 700.0);
    assert_eq!(harness.runtime.app().kept, vec![(0, 1.0)]);
    assert_eq!(harness.bounds_at(150.0, 590.0), Rect::new(0, 520, 300, 80));
}

#[test]
fn letting_go_of_a_tab_without_dragging_selects_it() {
    let mut harness = panels(&[&["一", "二"]], false, 400);
    // 两个标签各占一半：4 + 144 + 4 + 144 + 4。
    harness.click(200.0, 16.0);
    harness.settle();
    assert_eq!(harness.runtime.app().selected, vec!["二"]);

    let mut harness = panels(&[&["一", "二"]], true, 400);
    press(&mut harness, 60.0, 16.0);
    drag(&mut harness, 61.0, 17.0);
    release(&mut harness, 61.0, 17.0);
    assert_eq!(harness.runtime.app().selected, vec!["一"], "手抖一下还是点");
    assert!(harness.runtime.app().moved.is_empty());
}

#[test]
fn a_panel_dragged_onto_a_cells_middle_joins_it_and_onto_its_edge_opens_a_new_cell() {
    // 三格各有 32 的头：最小各 112，剩下 262 平分。三格是 0..199、200..400、401..600。
    let mut harness = panels(&[&["一"], &["二"], &["三"]], true, 600);
    press(&mut harness, 50.0, 16.0);
    drag(&mut harness, 150.0, 300.0);
    let joining = Rect::new(3, 203, 294, 194);
    assert_eq!(landing(&harness), joining, "叠进去的那一格亮起来");
    release(&mut harness, 150.0, 300.0);
    assert_eq!(harness.runtime.app().moved, vec![("一", DockDrop::Join(1))]);

    press(&mut harness, 50.0, 417.0);
    // 第二格的上四分之一：落在第一、二格之间，缝上一道线。
    drag(&mut harness, 150.0, 230.0);
    assert_eq!(landing(&harness), Rect::new(8, 199, 284, 2));
    release(&mut harness, 150.0, 230.0);
    assert_eq!(
        harness.runtime.app().moved,
        vec![("一", DockDrop::Join(1)), ("三", DockDrop::Gap(1))]
    );
    assert!(harness.runtime.app().selected.is_empty(), "拖了不算点");
}

/// 落点从一格挪到缝上：亮着的那块滑过去、收成一道线，不一下子换过去。
#[test]
fn the_lit_landing_glides_to_the_next_one() {
    let mut harness = panels(&[&["一"], &["二"], &["三"]], true, 600);
    press(&mut harness, 50.0, 16.0);
    drag(&mut harness, 150.0, 300.0);
    let from = landing(&harness);
    harness.send(InputEvent::PointerMoved { x: 150.0, y: 580.0 });
    let mut heights = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        heights.push(landing(&harness).height);
    }
    assert!(
        heights
            .iter()
            .any(|height| *height > 2 && *height < from.height),
        "{heights:?}"
    );
    assert_eq!(landing(&harness), Rect::new(8, 598, 284, 2));
}

#[test]
fn a_panel_put_back_where_it_was_changes_nothing() {
    let mut harness = panels(&[&["一"], &["二"]], true, 600);
    press(&mut harness, 50.0, 16.0);
    // 自己那格的中间、下边（自己独占一格，下面那条缝放回去也一样）。
    drag(&mut harness, 150.0, 150.0);
    drag(&mut harness, 150.0, 280.0);
    assert_eq!(
        harness.bounds_at(150.0, 150.0),
        harness.bounds_at(150.0, 140.0),
        "哪儿都不亮"
    );
    release(&mut harness, 150.0, 280.0);
    let app = harness.runtime.app();
    assert!(app.moved.is_empty() && app.selected.is_empty());
}

#[test]
fn the_cross_on_a_panels_head_closes_that_panel() {
    let mut harness = panels(&[&["一"], &["二", "三"]], true, 600);
    // 只有一个面板的格子能关时也有头，× 在最右边那 24 里。
    harness.click(286.0, 16.0);
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.closed, vec!["一"]);
    assert!(app.selected.is_empty() && app.moved.is_empty());
}

/// 应用重新描述了一遍、格子没变（不重排）：缝照样拖得动。
#[test]
fn the_seam_still_drags_after_an_unchanged_redescription() {
    let mut harness = panels(&[&["上"], &["下"]], false, 600);
    harness.change(|_| {});
    harness.settle();
    press(&mut harness, 150.0, 300.0);
    drag(&mut harness, 150.0, 350.0);
    release(&mut harness, 150.0, 350.0);
    assert_eq!(harness.runtime.app().kept.len(), 1);
}

/// 开关一格、把叠着的面板拖出来另起一格：没动过的那一格一点点让开、补上，不跳，底下一直不空。
#[test]
fn cells_grow_in_and_shrink_away_while_the_others_give_way() {
    let mut harness = panels(&[&["上"], &["中", "乙"], &["下"]], true, 700);
    let mut turns = |cells: Vec<(Vec<&'static str>, usize, f32)>| {
        let last = |harness: &Harness<Panels>| harness.bounds_at(150.0, 690.0);
        let mut heights = vec![last(&harness).height];
        harness.change(|app| app.cells = cells);
        while harness.wants_frame() {
            harness.frame();
            assert_eq!(last(&harness).bottom(), 700);
            heights.push(last(&harness).height);
        }
        let whole = (heights[heights.len() - 1] - heights[0]).abs();
        assert!(whole > 50, "{heights:?}");
        let farthest = heights.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        assert!(farthest.max() < Some(whole / 2), "{heights:?}");
    };
    turns(vec![(vec!["中", "乙"], 0, 1.5), (vec!["下"], 0, 1.5)]);
    turns(vec![
        (vec!["中"], 0, 1.0),
        (vec!["乙"], 0, 1.0),
        (vec!["下"], 0, 1.0),
    ]);
}

#[test]
fn escape_puts_a_dragged_panel_back() {
    let mut harness = panels(&[&["一"], &["二"], &["三"]], true, 600);
    let resting = harness.bounds_at(150.0, 300.0);
    press(&mut harness, 50.0, 16.0);
    drag(&mut harness, 150.0, 300.0);
    harness.escape();
    assert_eq!(harness.bounds_at(150.0, 300.0), resting, "哪儿都不亮");
    release(&mut harness, 150.0, 300.0);
    let app = harness.runtime.app();
    assert!(app.moved.is_empty() && app.selected.is_empty());
}
