//! 一格格能拖起来的（[`crate::pull_grid`]）：拖着时排成松手以后的样子，别的滑开；没处收的飞回来，被收下的淡掉、后面的补上。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{
    carry_area, container, fill, pull_grid, space, text, App, CellGrid, Element, Landing, Pull,
    PullGrid, Text, WindowId, MAIN_WINDOW,
};

/// 一行三格，一格 40 × 30。
const GRID: CellGrid = CellGrid {
    columns: 3,
    width: 40.0,
    height: 30.0,
};

struct Cells {
    names: Vec<&'static str>,
    lifted: Option<&'static str>,
    over: Option<(f32, f32)>,
}

impl Cells {
    /// 松手以后的样子。
    fn landed(&self) -> Vec<&'static str> {
        let (Some(lifted), Some((x, y))) = (self.lifted, self.over) else {
            return self.names.clone();
        };
        let mut names = self.names.clone();
        names.retain(|name| *name != lifted);
        names.insert(GRID.slot_at(x, y).min(names.len()), lifted);
        names
    }
}

impl App for Cells {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let names = self.landed();
        let face = |name: &'static str| -> Element<Cells> {
            container(text(name)).width(fill()).height(fill()).into()
        };
        let cells = names.iter().map(|name| face(name).key(*name)).collect();
        let shown = names.clone();
        let grid = pull_grid(cells, GRID).on_pull(
            move |_: &Cells, slot| face(shown[slot]),
            move |app: &mut Cells, slot, pull| {
                match pull {
                    Pull::At(..) => app.lifted = Some(names[slot]),
                    Pull::Back => app.lifted = None,
                    Pull::Dropped => {
                        let landed = app.landed();
                        let lifted = app.lifted.take().expect("拖着的");
                        app.names = landed;
                        if app.over.is_none() {
                            app.names.retain(|name| *name != lifted);
                        }
                    }
                }
                match app.over {
                    Some(_) => Landing::Refused,
                    None => Landing::Taken,
                }
            },
        );
        let area = carry_area(container(grid).width(120.0), |app: &mut Cells, over| {
            app.over = over;
        });
        crate::column(vec![area, space(fill(), fill()).into()]).into()
    }
}

fn opened(names: &[&'static str]) -> Harness<Cells> {
    let cells = Cells {
        names: names.to_vec(),
        lifted: None,
        over: None,
    };
    let mut harness = Harness::new(cells, 300, 200);
    harness.settle();
    harness
}

fn point(harness: &mut Harness<Cells>, (x, y): (f64, f64)) {
    harness.send(InputEvent::PointerMoved { x, y });
    harness.settle();
}

fn button(harness: &mut Harness<Cells>, (x, y): (f64, f64), pressed: bool) {
    let button = PointerButton::Primary;
    harness.send(match pressed {
        true => InputEvent::PointerPressed { x, y, button },
        false => InputEvent::PointerReleased { x, y, button },
    });
}

/// 各格的字画在哪，按现在的先后。
fn places(harness: &Harness<Cells>) -> Vec<(i32, i32)> {
    let names = harness.runtime.bounds_of::<Text>(MAIN_WINDOW);
    names.iter().map(|name| (name.x, name.y)).collect()
}

fn height(harness: &Harness<Cells>) -> i32 {
    harness.runtime.bounds_of::<PullGrid<Cells>>(MAIN_WINDOW)[0].height
}

#[test]
fn a_cell_dragged_inside_moves_to_the_slot_under_the_pointer() {
    let mut harness = opened(&["一", "二", "三", "四", "五"]);
    assert_eq!(height(&harness), 60);
    let slots = places(&harness);
    point(&mut harness, (20.0, 15.0));
    button(&mut harness, (20.0, 15.0), true);
    // 手抖一点不算拖开。
    point(&mut harness, (22.0, 15.0));
    assert_eq!(harness.runtime.app().lifted, None);
    point(&mut harness, (60.0, 45.0));
    assert_eq!(
        harness.runtime.app().landed(),
        ["二", "三", "四", "五", "一"]
    );
    button(&mut harness, (60.0, 45.0), false);
    harness.settle();
    assert_eq!(harness.runtime.app().names, ["二", "三", "四", "五", "一"]);
    assert_eq!(places(&harness), slots);
}

/// 拖到外面松手被收下：它淡掉，后面的滑过来补上，少了一行就矮下去，都不是一下子跳过去。
#[test]
fn a_cell_dropped_outside_goes_away_and_the_rest_slide_up() {
    let mut harness = opened(&["一", "二", "三", "四"]);
    let slots = places(&harness);
    point(&mut harness, (20.0, 15.0));
    button(&mut harness, (20.0, 15.0), true);
    point(&mut harness, (200.0, 150.0));
    assert_eq!(harness.runtime.app().landed(), ["一", "二", "三", "四"]);
    button(&mut harness, (200.0, 150.0), false);
    harness.frame();
    harness.frame();
    assert_eq!(harness.runtime.app().names, ["二", "三", "四"]);
    let shrinking = height(&harness);
    assert!((31..60).contains(&shrinking), "{shrinking}");
    harness.settle();
    assert_eq!(places(&harness), slots[..3]);
    assert_eq!(height(&harness), 30);
}

/// 应用自己换先后、多了一个：在的从画着的地方滑过去。
#[test]
fn cells_the_app_rearranges_slide_from_where_they_are_drawn() {
    let mut harness = opened(&["一", "二", "三"]);
    let slots = places(&harness);
    harness.change(|app| app.names = vec!["三", "一", "二", "四"]);
    harness.frame();
    let first = places(&harness);
    assert!(first[0].0 > slots[1].0, "第三格跳到了最前面：{first:?}");
    harness.settle();
    assert_eq!(places(&harness)[..3], slots);
    assert_eq!(height(&harness), 60);
}

/// 拖到一半按 Esc：在里面的滑回原来那一格，在外面的飞回来；都不改先后，松手也不算拿掉。
#[test]
fn escape_puts_a_dragged_cell_back() {
    for to in [(60.0, 45.0), (200.0, 150.0)] {
        let mut harness = opened(&["一", "二", "三", "四", "五"]);
        let slots = places(&harness);
        point(&mut harness, (20.0, 15.0));
        button(&mut harness, (20.0, 15.0), true);
        point(&mut harness, to);
        harness.escape();
        button(&mut harness, to, false);
        harness.settle();
        let app = harness.runtime.app();
        assert_eq!((app.lifted, app.over), (None, None));
        assert_eq!(app.names, ["一", "二", "三", "四", "五"]);
        assert_eq!(places(&harness), slots);
    }
}
