//! 照片墙（[`crate::wall`]）：每张照自己的长宽比占地方，一行排满宽。点、键盘、拉框照各张真占的地方来；照片多大是后来才
//! 知道的，知道了看着的不乱跳。

use std::rc::Rc;

use tondo::{InputEvent, Key, KeyInput, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::list::cell::Cell;
use crate::widgets::list::glow::Glow;
use crate::{fill, space, wall, App, Element, Selection, WindowId, MAIN_WINDOW};

/// 一项连四边的空 108 高：照片 100 高。
const TALL: f32 = 108.0;
/// 右边滚动条那一条。
const BAR: i32 = 14;
const WIDTH: i32 = 620 + BAR;

struct Photos {
    shapes: Rc<[f32]>,
    groups: Vec<(&'static str, usize)>,
    selection: Selection,
}

impl App for Photos {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let photos = wall(TALL, Rc::clone(&self.shapes), |_: &Photos, _| {
            space(fill(), fill()).into()
        });
        let photos = match self.groups.is_empty() {
            true => photos,
            false => photos.groups(self.groups.iter().copied()),
        };
        let count = self.shapes.len();
        photos
            .order(
                |index| index,
                move |index: &usize| (*index < count).then_some(*index),
            )
            .complete()
            .selection(self.selection.clone())
            .on_select(|app: &mut Photos, selection| app.selection = selection)
            .focused(true)
            .into()
    }
}

fn photos(shapes: &[f32], height: u32) -> Harness<Photos> {
    let app = Photos {
        shapes: shapes.into(),
        groups: Vec::new(),
        selection: Selection::default(),
    };
    let mut harness = Harness::new(app, WIDTH as u32, height);
    harness.settle();
    harness
}

fn cells(harness: &Harness<Photos>) -> Vec<Rect> {
    harness.runtime.bounds_of::<Cell<Photos>>(MAIN_WINDOW)
}

fn middle(rect: Rect) -> (f64, f64) {
    (
        f64::from(rect.x) + f64::from(rect.width) / 2.0,
        f64::from(rect.y) + f64::from(rect.height) / 2.0,
    )
}

fn chosen(harness: &Harness<Photos>) -> Vec<usize> {
    harness.runtime.app().selection.iter().collect()
}

fn press(harness: &mut Harness<Photos>, key: Key) -> Option<usize> {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Default::default(),
    }));
    harness.settle();
    harness.runtime.app().selection.cursor()
}

/// 横的、竖的、方的混着：头一行排满，同一行的一样高，宽是自己的长宽比。
#[test]
fn a_row_is_filled_with_pictures_of_their_own_shapes() {
    let harness = photos(&[1.5, 0.75, 1.0, 2.0, 1.5, 1.5, 1.0], 400);
    let cells = cells(&harness);
    let row: Vec<Rect> = cells.iter().copied().filter(|cell| cell.y == 0).collect();
    assert!(row.len() >= 4, "{row:?}");
    assert!(row.iter().all(|cell| cell.height == row[0].height));
    assert!(row.windows(2).all(|pair| pair[0].right() == pair[1].x));
    assert_eq!(row.last().unwrap().right(), WIDTH - BAR);
    let shape = f64::from(row[0].width - 8) / f64::from(row[0].height - 8);
    assert!((shape - 1.5).abs() < 0.03, "{shape}");
}

#[test]
fn keys_go_to_the_picture_right_below_or_beside() {
    // 头一行两张宽的，第二行五张，最后剩一张。
    let mut harness = photos(&[3.0, 3.0, 1.2, 1.2, 1.2, 1.2, 1.2, 1.0], 400);
    let all = cells(&harness);
    assert_eq!((all[0].y, all[1].y), (0, 0));
    assert!(all[2].y > 0 && all[6].y == all[2].y, "{all:?}");
    let (x, y) = middle(all[1]);
    harness.click(x, y);
    assert_eq!(press(&mut harness, Key::Down), Some(5), "正对着中间的那张");
    assert_eq!(press(&mut harness, Key::Up), Some(1));
    assert_eq!(
        press(&mut harness, Key::Right),
        Some(2),
        "右边没有了到下一行"
    );
    assert_eq!(press(&mut harness, Key::Left), Some(1));
    assert_eq!(press(&mut harness, Key::End), Some(7));
}

/// 选中的框正好围着那一张，指针点在两张中间的缝上不算。
#[test]
fn the_frame_goes_around_the_chosen_picture() {
    let mut harness = photos(&[1.5, 0.75, 1.0, 2.0], 400);
    let all = cells(&harness);
    let (x, y) = middle(all[1]);
    harness.click(x, y);
    assert_eq!(chosen(&harness), [1]);
    harness.settle();
    assert_eq!(harness.runtime.bounds_of::<Glow>(MAIN_WINDOW)[0], all[1]);
    harness.click(f64::from(all[1].right()), y);
    assert!(chosen(&harness).is_empty());
}

#[test]
fn a_box_takes_the_pictures_it_touches() {
    let mut harness = photos(&[3.0, 3.0, 1.5, 1.5, 1.5, 1.5, 1.0], 500);
    let all = cells(&harness);
    let gap = f64::from(all[2].right());
    let button = PointerButton::Primary;
    let y = f64::from(all[2].bottom() - 20);
    harness.send(InputEvent::PointerPressed { x: gap, y, button });
    for (x, y) in [(gap - 20.0, y - 10.0), (gap + 10.0, 30.0)] {
        harness.send(InputEvent::PointerMoved { x, y });
    }
    assert_eq!(chosen(&harness), [0, 3], "只碰到上面第一张和右边这张");
    harness.send(InputEvent::PointerReleased {
        x: gap,
        y: 30.0,
        button,
    });
}

/// 滚在中间时上面的才知道多大：看着的那几张还在原处。
#[test]
fn learning_the_shapes_above_leaves_what_is_in_sight_where_it_is() {
    let mut harness = photos(&[1.0; 300], 400);
    harness.wheel(100.0, 100.0, 8.0);
    harness.settle();
    let seen = |harness: &Harness<Photos>| {
        let first = cells(harness).into_iter().find(|cell| cell.y >= 0);
        first.expect("有看得见的").y
    };
    let before = seen(&harness);
    harness.change(|app| {
        let mut shapes = app.shapes.to_vec();
        shapes[..12].fill(2.0);
        app.shapes = shapes.into();
    });
    harness.frame();
    let moved = seen(&harness);
    assert!((moved - before).abs() <= 1, "{before} → {moved}");
    harness.settle();
    assert!((seen(&harness) - before).abs() <= 1);
}

/// 看得见的知道了多大：从原来的地方、原来的大小走过去，不是一下子换掉。
#[test]
fn a_picture_grows_into_its_own_shape() {
    let mut harness = photos(&[1.0; 12], 400);
    let before = cells(&harness)[1];
    harness.change(|app| {
        let mut shapes = app.shapes.to_vec();
        shapes[0] = 2.0;
        app.shapes = shapes.into();
    });
    harness.frame();
    let started = cells(&harness)[1];
    assert!(
        (started.x - before.x).abs() < 40,
        "{before:?} → {started:?}"
    );
    harness.settle();
    assert!(cells(&harness)[1].x > before.x + 60);
}

/// 窗口底下的才知道多大，接着拉宽窗口：看得见的直接排到新的宽，不当成换了看法慢慢走过去。
#[test]
fn shapes_learned_out_of_sight_do_not_make_a_resize_slide() {
    let mut harness = photos(&[1.0; 300], 400);
    harness.change(|app| {
        let mut shapes = app.shapes.to_vec();
        shapes[200..].fill(2.0);
        app.shapes = shapes.into();
    });
    harness.settle();
    harness.resize(WIDTH as u32 + 90, 400);
    harness.frame();
    let at_once = cells(&harness);
    harness.settle();
    assert_eq!(cells(&harness), at_once);
}

/// 十万张也只生成看得见的；组名那一行下面另起一行。
#[test]
fn only_what_is_in_sight_is_built_and_groups_start_their_own_rows() {
    let mut harness = photos(&vec![1.4; 100_000], 400);
    assert!(cells(&harness).len() < 30);
    assert_eq!(press(&mut harness, Key::End), Some(99_999));
    assert!(cells(&harness).len() < 30);

    let mut harness = photos(&[1.0; 8], 600);
    harness.change(|app| app.groups = vec![("今天", 2), ("昨天", 6)]);
    harness.settle();
    let cells = cells(&harness);
    assert_eq!((cells[0].y, cells[2].x), (40, 0));
    assert_eq!(cells[2].y, 40 + cells[0].height + 40);
}

/// 刚多出来的照片还没画过，按键就来了：照新的排法走。
#[test]
fn keys_right_after_more_pictures_came_know_where_the_new_ones_are() {
    let mut harness = photos(&[1.0; 3], 400);
    harness.change(|app| {
        app.shapes = vec![1.0; 40].into();
        app.selection = Selection::only(30);
    });
    let down = press(&mut harness, Key::Down).expect("选着一张");
    assert!((33..40).contains(&down), "{down}");
}

/// 一张不剩、又来了几张：没有能对着的那一项。
#[test]
fn a_wall_can_empty_and_fill_again() {
    let mut harness = photos(&[1.5; 4], 400);
    harness.change(|app| app.shapes = Rc::from([]));
    harness.settle();
    assert!(cells(&harness).is_empty());
    harness.change(|app| app.shapes = vec![1.5; 2].into());
    harness.settle();
    assert_eq!(cells(&harness).len(), 2);
}

/// 窗格拖得极窄也排得出来，再拖宽还是原来那样。
#[test]
fn a_wall_survives_having_no_room() {
    let mut harness = photos(&[1.5, 0.6, 2.0], 400);
    let before = cells(&harness);
    harness.resize(1, 400);
    harness.settle();
    harness.resize(WIDTH as u32, 400);
    harness.settle();
    assert_eq!(cells(&harness), before);
}
