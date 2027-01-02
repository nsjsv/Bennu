//! 网格里就地展开的文件夹：里面的接在它那一行下面，像抽屉一样拉开、推回；键盘、拉框、拖放按看着的先后走。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::cell::Cell;

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, PointerButton};

use super::harness::Harness;
use crate::widgets::list::cell;
use crate::{grid, text, App, Branch, Element, Fold, Selection, Unfolded, WindowId, MAIN_WINDOW};

/// 一行三格（右边留给滚动条的那一条 14 宽），一格 100 × 60。
const WIDTH: u32 = 314;
const HEIGHT: u32 = 300;
const CELL: f64 = 100.0;
const ROW: f64 = 60.0;
/// 换成列表时一行多高：同一个条目在列表里靠上得多。
const LINE: f32 = 20.0;
/// 展开的那一段上面、下面空多少。
const LEAD: f64 = 14.0;
const TRAIL: f64 = 12.0;
/// 小箭头离格子正中往右、离上边多少。
const CORNER: (f32, f32) = (20.0, 20.0);

struct Item {
    name: String,
    depth: usize,
    /// 能展开的里面有几个。
    holds: Option<usize>,
    open: bool,
}

struct Icons {
    items: Vec<Item>,
    selection: Selection,
    shown: Vec<std::ops::Range<usize>>,
    /// 生成过几格内容。
    built: Cell<usize>,
    /// 排成一行一个的列表。
    lined: bool,
}

impl Icons {
    fn new(items: impl IntoIterator<Item = (&'static str, Option<usize>)>) -> Self {
        let items = items.into_iter().map(|(name, holds)| Item {
            name: name.to_owned(),
            depth: 0,
            holds,
            open: false,
        });
        Self {
            items: items.collect(),
            selection: Selection::default(),
            shown: Vec::new(),
            built: Cell::new(0),
            lined: false,
        }
    }

    /// 第 `index` 个里面的有几个（连更深的）。
    fn inside(&self, index: usize) -> usize {
        let depth = self.items[index].depth;
        let deeper = self.items[index + 1..].iter();
        deeper.take_while(|item| item.depth > depth).count()
    }

    fn toggle(&mut self, index: usize) {
        let inside = self.inside(index);
        let item = &mut self.items[index];
        item.open = !item.open;
        let (depth, name) = (item.depth + 1, item.name.clone());
        let count = item.holds.expect("能展开的才有箭头");
        if item.open {
            let children = (0..count).map(|child| Item {
                name: format!("{name}{child}"),
                depth,
                // 里面的第一个也能展开。
                holds: (child == 0).then_some(2),
                open: false,
            });
            self.items.splice(index + 1..index + 1, children);
        } else {
            self.items.drain(index + 1..index + 1 + inside);
            self.selection = Selection::default();
        }
    }

    fn index(&self, name: &str) -> usize {
        let mut items = self.items.iter();
        items.position(|item| item.name == name).expect(name)
    }

    fn chosen(&self) -> Vec<&str> {
        let chosen = self.selection.iter();
        chosen.map(|item| self.items[item].name.as_str()).collect()
    }
}

impl App for Icons {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let names: std::rc::Rc<[String]> =
            self.items.iter().map(|item| item.name.clone()).collect();
        let positions = names.clone();
        let unfolded: Vec<Unfolded> = (0..self.items.len())
            .filter(|index| self.items[*index].open)
            .map(|item| Unfolded {
                item,
                len: self.inside(item),
            })
            .collect();
        let cell = |app: &Icons, index: usize| -> Element<Icons> {
            app.built.set(app.built.get() + 1);
            crate::container(text(app.items[index].name.clone()))
                .width(60.0)
                .height(40.0)
                .into()
        };
        let icons = match self.lined {
            true => crate::list(self.items.len(), LINE, cell),
            false => {
                let tile = (CELL as f32, ROW as f32);
                grid(self.items.len(), tile, cell).unfolded(unfolded)
            }
        };
        icons
            .order(
                move |index| names[index].clone(),
                move |name: &String| positions.iter().position(|other| other == name),
            )
            .outline(
                |app: &Icons, index| {
                    let item = &app.items[index];
                    let fold = match (item.holds, item.open) {
                        (None, _) => Fold::Leaf,
                        (Some(_), false) => Fold::Closed,
                        (Some(_), true) => Fold::Open,
                    };
                    Branch {
                        depth: item.depth,
                        fold,
                    }
                },
                Icons::toggle,
            )
            .unfold_corner(crate::Align::Center, CORNER.0, CORNER.1)
            .selection(self.selection.clone())
            .on_select(|app: &mut Icons, selection| app.selection = selection)
            .on_shown_runs(|app: &mut Icons, shown, _| app.shown = shown.to_vec())
            .into()
    }
}

/// 两行多一点：甲、乙（展开有 4 个）、丙、丁、戊（展开有 2 个）、己、庚。
fn icons() -> Harness<Icons> {
    let items = [
        ("甲", None),
        ("乙", Some(4)),
        ("丙", None),
        ("丁", None),
        ("戊", Some(2)),
        ("己", None),
        ("庚", None),
    ];
    let mut harness = Harness::new(Icons::new(items), WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn toggle(harness: &mut Harness<Icons>, name: &str) {
    let index = harness.runtime.app().index(name);
    harness.change(|app| app.toggle(index));
}

/// 第 `column` 列、上边在 `top` 的那一格的正中。
fn middle(column: usize, top: f64) -> (f64, f64) {
    (CELL * (column as f64 + 0.5), top + ROW / 2.0)
}

/// 点那一格选中的是谁。
fn at(harness: &mut Harness<Icons>, column: usize, top: f64) -> String {
    let (x, y) = middle(column, top);
    harness.click(x, y);
    harness.settle();
    harness.runtime.app().chosen().join(" ")
}

fn press(harness: &mut Harness<Icons>, key: Key, shift: bool) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
    }));
    harness.settle();
}

#[test]
fn what_is_inside_a_folder_is_laid_out_below_its_whole_row() {
    let mut harness = icons();
    toggle(&mut harness, "乙");
    harness.settle();
    assert_eq!(at(&mut harness, 2, 0.0), "丙", "这一行没断开");
    let inside = ROW + LEAD;
    assert_eq!(at(&mut harness, 0, inside), "乙0");
    assert_eq!(at(&mut harness, 0, inside + ROW), "乙3");
    let after = inside + 2.0 * ROW + TRAIL;
    assert_eq!(at(&mut harness, 0, after), "丁");
    toggle(&mut harness, "乙");
    harness.settle();
    assert_eq!(at(&mut harness, 0, ROW), "丁");
}

/// 拉到一半收起、收到一半再拉开、一个还在拉又拉开它里面的、同时拉开下面的：每一帧都对得上，最后各在各的地方。
#[test]
fn drawers_change_their_mind_halfway() {
    let mut harness = icons();
    for steps in [["乙", "乙", "乙"], ["乙0", "戊", "乙"], ["乙", "戊", "乙"]] {
        for name in steps {
            toggle(&mut harness, name);
            for _ in 0..5 {
                harness.frame();
            }
        }
        harness.settle();
    }
    let names = |app: &Icons| app.items.iter().map(|item| item.name.clone()).collect();
    let left: Vec<String> = names(harness.runtime.app());
    assert_eq!(left, ["甲", "乙", "丙", "丁", "戊", "己", "庚"]);
    assert_eq!(at(&mut harness, 1, ROW), "戊");
}

/// 拉开时里面的从那一行下面滑出来：还没出来的一截裁掉，不盖着那一行；下面的跟着往下走，不跳。推回去也一样。
#[test]
fn a_drawer_slides_out_from_under_the_row_and_pushes_the_rest_down() {
    let mut harness = icons();
    harness.send(InputEvent::PointerMoved { x: 250.0, y: 280.0 });
    harness.settle();
    // 戊在第二行中间，里面的第一个滑出来时从丁（第二行第一格）底下过。
    let under = |harness: &Harness<Icons>| -> Vec<[u8; 4]> {
        let rows = (ROW as i32..2 * ROW as i32).flat_map(|y| (0..CELL as i32).map(move |x| (x, y)));
        rows.map(|(x, y)| harness.pixel(x, y)).collect()
    };
    let before = under(&harness);
    let last = harness.runtime.app().items.len() - 1;
    for (opening, last) in [(true, last + 2), (false, last)] {
        toggle(&mut harness, "戊");
        let mut tops = Vec::new();
        while harness.wants_frame() {
            harness.frame();
            assert!(
                under(&harness) == before,
                "第 {} 帧盖着上面那一行",
                tops.len()
            );
            let cells = harness.runtime.bounds_of::<cell::Cell<Icons>>(MAIN_WINDOW);
            tops.push(cells[last].y);
        }
        let moved = (LEAD + ROW + TRAIL) as i32;
        let (first, rest) = (tops[0], tops[tops.len() - 1]);
        assert_eq!(rest - first, if opening { moved } else { -moved });
        assert!(
            tops.iter().any(|top| *top != first && *top != rest),
            "{tops:?}"
        );
        if !opening {
            tops.reverse();
        }
        assert!(tops.is_sorted(), "一路往一边走：{tops:?}");
    }
}

/// 列表换成网格：展开的那层底就地淡入，里面的从原来那一行滑过来，一路都整个看得见。
#[test]
fn what_is_inside_stays_whole_while_the_list_turns_into_a_grid() {
    let mut harness = icons();
    harness.change(|app| app.lined = true);
    toggle(&mut harness, "乙");
    harness.settle();
    let ink = |harness: &Harness<Icons>, place: usize| {
        let cell = harness.runtime.bounds_of::<cell::Cell<Icons>>(MAIN_WINDOW)[place];
        // 字在格子的左上角；右边是会重叠的别的格子。
        let lit = |(x, y)| {
            harness.pixel(x, y)[..3]
                .iter()
                .all(|channel| *channel > 160)
        };
        let area =
            (cell.y..cell.y + LINE as i32).flat_map(|y| (cell.x..cell.x + 40).map(move |x| (x, y)));
        area.filter(|at| lit(*at)).count()
    };
    // 乙0：列表里紧跟着乙，网格里在整行（甲乙丙）后面。
    let whole = ink(&harness, 2);
    harness.change(|app| app.lined = false);
    harness.frame();
    let left = ink(&harness, 3);
    assert!(left * 2 > whole, "{left} / {whole}");
}

/// 上下键按看着的行走，左右键一格一格走，都走进展开的里面再走出来；按着 Shift 连选的是看着的这一串。
#[test]
fn arrows_walk_through_what_is_unfolded_in_the_order_it_is_seen() {
    let mut harness = icons();
    toggle(&mut harness, "乙");
    harness.settle();
    assert_eq!(at(&mut harness, 1, 0.0), "乙");
    let mut walked = Vec::new();
    for key in [
        Key::Down,
        Key::Down,
        Key::Down,
        Key::Up,
        Key::Right,
        Key::Left,
        Key::Left,
    ] {
        press(&mut harness, key, false);
        walked.push(harness.runtime.app().chosen().join(" "));
    }
    assert_eq!(walked, ["乙1", "乙3", "丁", "乙3", "丁", "乙3", "乙2"]);
    assert_eq!(at(&mut harness, 2, 0.0), "丙");
    press(&mut harness, Key::Right, true);
    press(&mut harness, Key::Right, true);
    let mut chosen = harness.runtime.app().chosen();
    chosen.sort_unstable();
    assert_eq!(chosen, ["丙", "乙0", "乙1"], "不带上夹在中间的条目");
}

/// 拉框框住的是看着的：从展开的里面拉到下面那一行，两边碰到的都选上。
#[test]
fn a_box_takes_what_it_touches_inside_and_outside_a_folder() {
    let mut harness = icons();
    toggle(&mut harness, "乙");
    harness.settle();
    let below = ROW + LEAD + 2.0 * ROW + TRAIL;
    let (from, to) = ((195.0, ROW + LEAD + ROW + 5.0), (CELL + 40.0, below + 30.0));
    harness.send(InputEvent::PointerMoved {
        x: from.0,
        y: from.1,
    });
    harness.send(InputEvent::PointerPressed {
        x: from.0,
        y: from.1,
        button: PointerButton::Primary,
    });
    for step in 1..=4 {
        let part = f64::from(step) / 4.0;
        harness.send(InputEvent::PointerMoved {
            x: from.0 + (to.0 - from.0) * part,
            y: from.1 + (to.1 - from.1) * part,
        });
        harness.frame();
    }
    harness.send(InputEvent::PointerReleased {
        x: to.0,
        y: to.1,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(harness.runtime.app().chosen(), ["戊"]);
}

/// 窗口变窄，一行少一格：展开的还在它那一行下面，选中的还是那一个；报给应用的是哪几个条目。
#[test]
fn another_width_keeps_the_drawer_below_its_folder() {
    let mut harness = icons();
    toggle(&mut harness, "乙");
    harness.settle();
    assert_eq!(at(&mut harness, 0, ROW + LEAD + ROW), "乙3");
    let width = WIDTH - CELL as u32;
    let height = HEIGHT;
    let size = tondo::Size { width, height };
    harness.runtime.configure(MAIN_WINDOW, size, 1.0);
    harness.resize(width, height);
    harness.frame();
    let settled = harness.runtime.bounds_of::<cell::Cell<Icons>>(MAIN_WINDOW);
    harness.settle();
    let cells = harness.runtime.bounds_of::<cell::Cell<Icons>>(MAIN_WINDOW);
    assert_eq!(settled, cells, "跟着就变，不动");
    assert_eq!(harness.runtime.app().chosen(), ["乙3"]);
    assert_eq!(at(&mut harness, 1, ROW + LEAD + ROW), "乙3");
    assert_eq!(at(&mut harness, 1, 0.0), "乙");
    assert_eq!(at(&mut harness, 0, ROW + LEAD + 2.0 * ROW + TRAIL), "丙");
}

/// 展开一个很大的文件夹：只生成看得见的，报给应用的是看着的那几段。
#[test]
fn a_huge_folder_builds_only_what_is_seen() {
    let mut items = vec![("大", Some(50_000))];
    items.extend((0..6).map(|_| ("小", None)));
    let mut app = Icons::new(items);
    for (index, item) in app.items.iter_mut().enumerate() {
        item.name += &index.to_string();
    }
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    harness.runtime.app().built.set(0);
    toggle(&mut harness, "大0");
    harness.settle();
    harness.frames(1);
    harness.settle();
    let cells = 3 * (f64::from(HEIGHT) / ROW + 2.0) as usize;
    let built = harness.runtime.app().built.get();
    assert!(built <= 4 * cells, "生成了 {built} 格");
    let shown = harness.runtime.app().shown.clone();
    assert_eq!(shown[0], 0..1);
    assert!(shown.iter().any(|run| run.start == 1), "里面的：{shown:?}");
    assert!(shown.contains(&(50_001..50_003)), "这一行剩下的：{shown:?}");
}

/// 展开的一段在底边外面：滚到看得见它。
#[test]
fn opening_near_the_bottom_brings_the_drawer_into_view() {
    let items = (0..18).map(|index| match index {
        12 => ("夹", Some(3)),
        _ => ("文", None),
    });
    let mut app = Icons::new(items);
    for (index, item) in app.items.iter_mut().enumerate() {
        item.name += &index.to_string();
    }
    let mut harness = Harness::new(app, WIDTH, HEIGHT);
    harness.settle();
    toggle(&mut harness, "夹12");
    harness.settle();
    // 夹在第五行，正好在底边上：滚上去一段，它里面那一行在最下面。
    let bottom = f64::from(HEIGHT) - TRAIL - ROW;
    assert_eq!(at(&mut harness, 0, bottom), "夹120");
}

/// 小箭头：指针不在时看不见，来了就有，点它展开、不选中。
#[test]
fn the_chevron_shows_on_hover_and_toggles_without_selecting() {
    let mut harness = icons();
    let (x, y) = (CELL * 1.5 + f64::from(CORNER.0), 10.0 + f64::from(CORNER.1));
    let (px, py) = (x as i32 - 6, y as i32 - 6);
    let hidden = harness.pixel(px, py);
    harness.send(InputEvent::PointerMoved { x, y });
    harness.settle();
    assert_ne!(harness.pixel(px, py), hidden);
    harness.click(x, y);
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.inside(app.index("乙")), 4);
    assert!(app.selection.is_empty());
}
