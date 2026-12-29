//! 列表、网格怎么选：点、Ctrl 点、Shift 点、按在已选中的上松开、空白处、双击、右键、拖走。每一帧
//! 照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton, Transfer};

use super::harness::Harness;
use crate::{list, text, App, Element, ScrollMotion, Selection, Settled, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;
const ROW: f64 = 28.0;

#[derive(Default)]
struct Folder {
    count: usize,
    selection: Selection,
    opened: Vec<usize>,
    /// 选中改了几次。
    chosen: usize,
    /// 每次定下来时选着哪些，怎么定的。
    settled: Vec<(Vec<usize>, Settled)>,
    blank_double_clicks: usize,
}

impl App for Folder {
    fn view(&self, _window: WindowId) -> Element<Self> {
        list(self.count, ROW as f32, |_: &Folder, index| {
            text(format!("文件 {index}")).into()
        })
        .selection(self.selection.clone())
        .on_select(|app: &mut Folder, selection| {
            app.selection = selection;
            app.chosen += 1;
        })
        .on_settled(|app: &mut Folder, how| {
            app.settled.push((app.selection.iter().collect(), how));
        })
        .on_menu_target(|app: &mut Folder, target| app.selection = target)
        .on_activate(|app: &mut Folder, index| app.opened.push(index))
        .on_blank_double_click(|app: &mut Folder| app.blank_double_clicks += 1)
        .drag(|_: &mut Folder, selection: &Selection| {
            let addresses = selection.iter().map(|index| format!("file:///{index}"));
            Transfer::Files(addresses.collect::<Vec<_>>().into())
        })
        .into()
    }
}

fn folder(count: usize) -> Harness<Folder> {
    let mut harness = Harness::new(
        Folder {
            count,
            ..Folder::default()
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness
}

/// 第 `index` 行的中间偏左（字上）。
fn row(index: usize) -> (f64, f64) {
    (30.0, ROW * index as f64 + ROW / 2.0)
}

fn hold(harness: &mut Harness<Folder>, ctrl: bool, shift: bool) {
    harness.send(InputEvent::Modifiers(Modifiers {
        ctrl,
        shift,
        ..Modifiers::default()
    }));
}

fn click(harness: &mut Harness<Folder>, (x, y): (f64, f64)) {
    harness.click(x, y);
    harness.settle();
}

fn selected(harness: &Harness<Folder>) -> Vec<usize> {
    harness.runtime.app().selection.iter().collect()
}

#[test]
fn a_click_selects_only_that_row_and_ctrl_click_toggles() {
    let mut harness = folder(50);
    click(&mut harness, row(2));
    assert_eq!(selected(&harness), [2]);
    hold(&mut harness, true, false);
    click(&mut harness, row(5));
    assert_eq!(selected(&harness), [2, 5]);
    assert_eq!(harness.runtime.app().selection.anchor(), Some(5));
    click(&mut harness, row(2));
    assert_eq!(selected(&harness), [5], "再 Ctrl 点一下去掉");
    hold(&mut harness, false, false);
    click(&mut harness, row(7));
    assert_eq!(selected(&harness), [7], "不按键点只选它");
}

#[test]
fn shift_click_spans_from_the_anchor_and_ctrl_shift_adds_the_span() {
    let mut harness = folder(50);
    click(&mut harness, row(3));
    hold(&mut harness, false, true);
    click(&mut harness, row(6));
    assert_eq!(selected(&harness), [3, 4, 5, 6]);
    let selection = &harness.runtime.app().selection;
    assert_eq!((selection.anchor(), selection.cursor()), (Some(3), Some(6)));
    click(&mut harness, row(1));
    assert_eq!(selected(&harness), [1, 2, 3], "起点不动，换一头重连");
    hold(&mut harness, true, false);
    click(&mut harness, row(8));
    hold(&mut harness, true, true);
    click(&mut harness, row(10));
    assert_eq!(
        selected(&harness),
        [1, 2, 3, 8, 9, 10],
        "Ctrl+Shift 加上一段"
    );
}

#[test]
fn pressing_a_selected_row_keeps_the_selection_until_released_without_dragging() {
    let mut harness = folder(50);
    click(&mut harness, row(2));
    hold(&mut harness, false, true);
    click(&mut harness, row(5));
    hold(&mut harness, false, false);
    let (x, y) = row(3);
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(
        selected(&harness),
        [2, 3, 4, 5],
        "按着时还是几个都选着，好拖走"
    );
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(selected(&harness), [3], "没拖就松开：只选它");
}

#[test]
fn a_click_on_blank_space_clears_unless_ctrl_is_held() {
    let mut harness = folder(3);
    click(&mut harness, row(1));
    hold(&mut harness, true, false);
    click(&mut harness, row(6));
    assert_eq!(selected(&harness), [1], "按着 Ctrl 点空白不清");
    hold(&mut harness, false, false);
    click(&mut harness, row(6));
    assert!(selected(&harness).is_empty(), "最后一行下面是空白");
}

#[test]
fn a_double_click_opens_the_row() {
    let mut harness = folder(50);
    let (x, y) = row(4);
    harness.click(x, y);
    harness.click(x, y);
    harness.settle();
    assert_eq!(harness.runtime.app().opened, [4]);
    assert_eq!(selected(&harness), [4]);
}

/// 空白处双击：第一下清空（本来就没选也交一次，别的列表里可能选着），第二下只做双击那件事。先按着 Ctrl 点一下、
/// 先点在一行上，都不算第一下。
#[test]
fn a_double_click_on_blank_space_does_its_own_thing() {
    let mut harness = folder(3);
    let blank = row(6);
    harness.click(blank.0, blank.1);
    harness.click(blank.0, blank.1);
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!((app.chosen, app.blank_double_clicks), (1, 1));

    let mut harness = folder(3);
    hold(&mut harness, true, false);
    harness.click(blank.0, blank.1);
    hold(&mut harness, false, false);
    harness.click(blank.0, blank.1);
    harness.settle();
    assert_eq!(harness.runtime.app().blank_double_clicks, 0);
}

#[test]
fn a_right_click_only_tells_what_the_menu_is_for() {
    let mut harness = folder(50);
    click(&mut harness, row(1));
    hold(&mut harness, false, true);
    click(&mut harness, row(3));
    hold(&mut harness, false, false);
    let right = |harness: &mut Harness<Folder>, (x, y): (f64, f64)| {
        harness.send(InputEvent::PointerMoved { x, y });
        harness.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Secondary,
        });
        harness.send(InputEvent::PointerReleased {
            x,
            y,
            button: PointerButton::Secondary,
        });
        harness.settle();
    };
    right(&mut harness, row(2));
    assert_eq!(
        selected(&harness),
        [1, 2, 3],
        "右键选中的那几个里的一个：菜单对着这几个"
    );
    assert_eq!(harness.runtime.app().selection.cursor(), Some(2));
    let chosen = harness.runtime.app().chosen;
    right(&mut harness, row(9));
    assert_eq!(selected(&harness), [9]);
    assert_eq!(harness.runtime.app().chosen, chosen, "右键不算选中");
}

#[test]
fn dragging_a_selected_row_takes_every_selected_file_and_shows_the_pressed_row() {
    let mut harness = folder(50);
    click(&mut harness, row(2));
    hold(&mut harness, true, false);
    click(&mut harness, row(4));
    hold(&mut harness, false, false);
    let (x, y) = row(4);
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    let requests = harness.request(InputEvent::PointerMoved { x: x + 30.0, y });
    let drag = requests.drag.expect("挪开就拖");
    assert_eq!(
        drag.transfer,
        Transfer::Files(vec!["file:///2".into(), "file:///4".into()].into())
    );
    let image = drag.image.expect("有跟着指针的图");
    // 卡片（四周留 34 像素给影子，最宽 320）右上角标着个数：那一块是强调色。
    let accent = harness.runtime.common.shared.theme.palette.accent;
    let badge = image.canvas.rgba_at(34 + 320 - 8, 34);
    let byte = |value: f32| (value * 255.0).round() as u8;
    assert_eq!(
        badge,
        [byte(accent.r), byte(accent.g), byte(accent.b), 255],
        "拖的是两个：卡片右上角标着个数"
    );
    assert!(
        image.canvas.height() < HEIGHT / 2,
        "图是按住的那一行（加上四周的影子），不是整个列表：{}",
        image.canvas.height()
    );
}

/// 点了松开、方向键挪过去才算定下来：按下时、拖走、按着 Ctrl 和 Shift 选好几个都不算。
#[test]
fn a_choice_settles_on_a_still_release_or_a_plain_arrow_key() {
    let mut harness = folder(5);
    let button = PointerButton::Primary;
    let (x, y) = row(2);
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed { x, y, button });
    assert_eq!(selected(&harness), [2]);
    assert!(harness.runtime.app().settled.is_empty(), "还按着");
    harness.send(InputEvent::PointerReleased { x, y, button });
    press_key(&mut harness, Key::Down, None, false, false);
    press_key(&mut harness, Key::Down, None, false, true);
    hold(&mut harness, true, false);
    click(&mut harness, row(0));
    hold(&mut harness, false, false);
    click(&mut harness, (row(0).0, ROW * 7.0));
    let settled = [
        (vec![2], Settled::Clicked),
        (vec![3], Settled::Stepped),
        (vec![], Settled::Clicked),
    ];
    assert_eq!(harness.runtime.app().settled, settled);

    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.request(InputEvent::PointerMoved { x: x + 30.0, y });
    harness.send(InputEvent::PointerReleased { x, y, button });
    assert_eq!(harness.runtime.app().settled, settled, "拖走了");
}

/// 什么都没选时：上下键从头一个开始；左右在一列的列表里不是挪动，留给应用（分栏里换一栏）。
#[test]
fn left_and_right_choose_nothing_in_a_list_of_one_column() {
    let mut harness = folder(5);
    // 点空白处：焦点到列表上，什么都没选。
    click(&mut harness, (row(0).0, ROW * 7.0));
    for key in [Key::Left, Key::Right] {
        press_key(&mut harness, key, None, false, false);
        assert_eq!(selected(&harness), []);
    }
    press_key(&mut harness, Key::Down, None, false, false);
    assert_eq!(selected(&harness), [0]);
}

/// 图标网格：每格 100×100，内容 80×80 放在正中，格子之间有空白能拉框。
#[derive(Default)]
struct Shelf {
    selection: Selection,
}

impl App for Shelf {
    fn view(&self, _window: WindowId) -> Element<Self> {
        crate::grid(10_000, (100.0, 100.0), |_: &Shelf, index| {
            text(format!("{index}")).width(80).height(80).into()
        })
        .selection(self.selection.clone())
        .on_select(|app: &mut Shelf, selection| app.selection = selection)
        .into()
    }
}

fn shelf() -> Harness<Shelf> {
    let mut harness = Harness::new(Shelf::default(), WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn shelf_selected(harness: &Harness<Shelf>) -> Vec<usize> {
    harness.runtime.app().selection.iter().collect()
}

/// 从 `from` 按下拖到 `to`，`release` 才松开。
fn band(harness: &mut Harness<Shelf>, from: (f64, f64), to: (f64, f64), release: bool) {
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
        let t = f64::from(step) / 4.0;
        harness.send(InputEvent::PointerMoved {
            x: from.0 + (to.0 - from.0) * t,
            y: from.1 + (to.1 - from.1) * t,
        });
        harness.frame();
    }
    // 按着停在边上是一直在自动滚的（新框上的底色一格格淡入），松开了才会停。
    if release {
        harness.send(InputEvent::PointerReleased {
            x: to.0,
            y: to.1,
            button: PointerButton::Primary,
        });
        harness.settle();
    }
}

#[test]
fn a_band_from_blank_space_selects_only_the_cells_it_touches() {
    let mut harness = shelf();
    // 346 宽放 3 列，每格约 115 宽：内容在格子里约 18..98、10..90。
    band(&mut harness, (5.0, 5.0), (130.0, 150.0), true);
    assert_eq!(
        shelf_selected(&harness),
        [0, 3],
        "第二列的内容从 133 起，框没碰到"
    );
    assert!(!harness.wants_frame(), "松开以后停住");
    let strips = harness
        .runtime
        .bounds_of::<crate::widgets::list::cell::Strip>(MAIN_WINDOW);
    assert!(strips.is_empty(), "框收掉了：{strips:?}");
    // 按着 Ctrl 再拉一个：加在原来的上面。
    harness.send(InputEvent::Modifiers(Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }));
    band(&mut harness, (340.0, 5.0), (240.0, 50.0), true);
    assert_eq!(shelf_selected(&harness), [0, 2, 3]);
}

#[test]
fn a_band_dragged_to_the_bottom_edge_scrolls_and_keeps_growing() {
    let mut harness = shelf();
    band(
        &mut harness,
        (5.0, 5.0),
        (200.0, f64::from(HEIGHT) - 4.0),
        false,
    );
    harness.frames(30);
    let grown = shelf_selected(&harness);
    // 指针伸进底边那条 28 像素：每秒滚 560 像素，半秒滚下去快 3 行，起初框住的是前 3 行的两列。
    assert!(
        grown.len() >= 12,
        "滚下去了，框住的比起初的 6 个多：{grown:?}"
    );
    assert!(
        grown.contains(&12),
        "第 5 行（起初看不见）也框上了：{grown:?}"
    );
    assert!(
        grown.contains(&0) && grown.contains(&1),
        "框的起点跟着内容滚上去了还在"
    );
    assert!(!grown.contains(&2), "第三列没框住");
    harness.send(InputEvent::PointerReleased {
        x: 200.0,
        y: f64::from(HEIGHT) - 4.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert!(!harness.wants_frame(), "松开就不滚了");
    // 松开那一下离上一帧又过了一帧的时间，可能又滚了一点：松开时的留着，之后不再变。
    let released = shelf_selected(&harness);
    assert!(grown.iter().all(|index| released.contains(index)));
    harness.frames(10);
    assert_eq!(shelf_selected(&harness), released);
}

fn press_key<A: App>(
    harness: &mut Harness<A>,
    key: Key,
    text: Option<&str>,
    ctrl: bool,
    shift: bool,
) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(String::from),
        modifiers: Modifiers {
            ctrl,
            shift,
            ..Modifiers::default()
        },
    }));
    harness.settle();
}

#[test]
fn arrow_keys_move_shift_extends_and_ctrl_moves_only_the_focus() {
    let mut harness = folder(50);
    click(&mut harness, row(2));
    press_key(&mut harness, Key::Down, None, false, false);
    assert_eq!(selected(&harness), [3]);
    press_key(&mut harness, Key::Down, None, false, true);
    press_key(&mut harness, Key::Down, None, false, true);
    assert_eq!(selected(&harness), [3, 4, 5]);
    press_key(&mut harness, Key::Down, None, true, false);
    let selection = &harness.runtime.app().selection;
    assert_eq!(
        selection.iter().collect::<Vec<_>>(),
        [3, 4, 5],
        "Ctrl 只挪焦点"
    );
    assert_eq!(selection.cursor(), Some(6));
    press_key(&mut harness, Key::Other, Some(" "), true, false);
    assert_eq!(selected(&harness), [3, 4, 5, 6], "Ctrl+空格选上焦点那个");
    press_key(&mut harness, Key::Other, Some("a"), true, false);
    assert_eq!(harness.runtime.app().selection.len(), 50);
    press_key(&mut harness, Key::PageDown, None, false, false);
    assert_eq!(selected(&harness), [16], "从焦点往下翻一屏（10 行）");
    press_key(&mut harness, Key::End, None, false, false);
    assert_eq!(selected(&harness), [49]);
    // 滚到底：最后一行贴着底边。
    harness.click(30.0, f64::from(HEIGHT) - ROW / 2.0);
    harness.settle();
    assert_eq!(
        selected(&harness),
        [49],
        "最后一行滚进来了，现在在最底下那一行"
    );
    press_key(&mut harness, Key::Enter, None, false, false);
    assert_eq!(harness.runtime.app().opened, [49]);
}

#[test]
fn in_a_grid_left_and_right_step_one_cell_and_up_and_down_one_row() {
    let mut harness = shelf();
    // 第二行第二格（3 列）。
    harness.click(172.0, 150.0);
    harness.settle();
    assert_eq!(shelf_selected(&harness), [4]);
    let mut walk = |key: Key| {
        press_key(&mut harness, key, None, false, false);
        harness.runtime.app().selection.cursor()
    };
    assert_eq!(walk(Key::Right), Some(5));
    assert_eq!(walk(Key::Down), Some(8));
    assert_eq!(walk(Key::Left), Some(7));
    assert_eq!(walk(Key::Up), Some(4));
    assert_eq!(walk(Key::End), Some(9_999));
    assert_eq!(walk(Key::Down), Some(9_999), "最后一行往下不动");
    assert_eq!(walk(Key::Up), Some(9_996));
}

#[test]
fn neighbouring_selected_rows_join_into_one_block_and_a_moved_focus_gets_a_ring() {
    let mut harness = folder(50);
    click(&mut harness, row(2));
    hold(&mut harness, false, true);
    click(&mut harness, row(4));
    hold(&mut harness, false, false);
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    // 右边没有字：只看底色。
    let x = 300;
    let at = |harness: &Harness<Folder>, y: f64| harness.pixel(x, y as i32);
    let block = at(&harness, ROW * 3.5);
    assert_eq!(at(&harness, ROW * 3.0), block, "第二、三行之间没有缝");
    assert_eq!(at(&harness, ROW * 3.0 - 1.0), block);
    assert_ne!(at(&harness, ROW * 2.0), block, "整块最上面留着缝");
    assert_ne!(at(&harness, ROW * 5.0 - 1.0), block, "整块最下面留着缝");
    // Ctrl+↓：焦点挪到没选中的第五行，那一行画一圈细边。
    let plain = at(&harness, ROW * 6.0 + 1.0);
    press_key(&mut harness, Key::Down, None, true, false);
    assert_ne!(at(&harness, ROW * 5.0 + 1.0), plain, "焦点那一行有边");
    assert_eq!(at(&harness, ROW * 5.5), plain, "边里面不填");
}

/// 看得见的条目换了就告诉应用（应用只为这几行读缩略图）：开头报一次，没动不报；滚的一路上说在滚（应用先不解图），停稳了
/// 说一声停了。
#[test]
fn the_list_tells_the_app_which_rows_it_shows() {
    #[derive(Default)]
    struct Shown {
        reports: Vec<(std::ops::Range<usize>, ScrollMotion)>,
    }
    impl App for Shown {
        fn view(&self, _window: WindowId) -> Element<Self> {
            list(10_000, ROW as f32, |_: &Shown, index| {
                text(format!("文件 {index}")).into()
            })
            .on_shown(|app: &mut Shown, rows, motion| app.reports.push((rows, motion)))
            .into()
        }
    }
    // 报给应用在排完以后的那次醒来里（平台按 `next_wakeup` 叫醒画一帧）。
    let wake = |harness: &mut Harness<Shown>| {
        harness.settle();
        harness.frames(1);
        harness.settle();
    };
    let mut harness = Harness::new(Shown::default(), WIDTH, HEIGHT);
    wake(&mut harness);
    let first = harness.runtime.app().reports.clone();
    assert_eq!(first.len(), 1, "{first:?}");
    let (rows, motion) = first[0].clone();
    assert_eq!((rows.start, motion), (0, ScrollMotion::Resting));
    assert!(rows.end * ROW as usize >= HEIGHT as usize, "{first:?}");
    harness.frames(3);
    assert_eq!(harness.runtime.app().reports.len(), 1, "没动不报");

    harness.send(InputEvent::Scroll {
        x: 100.0,
        y: 100.0,
        axis: tondo::Axis::Vertical,
        delta: tondo::ScrollDelta::Steps(10.0),
    });
    wake(&mut harness);
    let reports = harness.runtime.app().reports[1..].to_vec();
    let ((last, stopped), on_the_way) = reports.split_last().expect("滚了要报");
    assert_eq!(*stopped, ScrollMotion::Resting, "停稳了报一次停了");
    assert!(on_the_way.len() > 1, "{reports:?}");
    let moving = |(_, motion): &(_, ScrollMotion)| *motion == ScrollMotion::Moving;
    assert!(on_the_way.iter().all(moving), "{reports:?}");
    // 一格滚三行。
    assert_eq!(*last, 30..30 + rows.end);
}
