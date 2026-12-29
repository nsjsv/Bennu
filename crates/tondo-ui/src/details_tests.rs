//! 详细列表：行和列头对齐、列头钉在上面（滚的时候不重画）、点标题排序、拖缝改宽、横着滚。每一帧
//! 照样核对两条不变量（见 [`super::harness`]）。

use tondo::{
    Application, Axis, InputEvent, Modifiers, PointerButton, PointerShape, Rect, ScrollDelta,
};

use super::harness::Harness;
use crate::{
    details, text, Align, App, Column, Element, Selection, SortOrder, WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 420;
const HEIGHT: u32 = 300;
const ROW: f64 = 28.0;
/// 列头多高；列表右边留给竖着的滚动条多宽。
const HEADER: f64 = 32.0;
const GUTTER: f64 = 14.0;

struct Sheet {
    count: usize,
    titles: Vec<&'static str>,
    widths: Vec<f32>,
    /// 名称列分多出来的宽：拖过缝以后不再分，每列照拖的宽排。
    grow: bool,
    sort: (usize, SortOrder),
    selection: Selection,
    /// 松开时报的各列宽（存设置的那一次）。
    kept: Vec<Vec<f32>>,
}

impl App for Sheet {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let columns = self
            .titles
            .iter()
            .zip(&self.widths)
            .enumerate()
            .map(|(index, (title, width))| {
                let column = Column::new(*title, *width);
                match index {
                    0 if self.grow => column.grow(),
                    1 => column.align(Align::End),
                    _ => column,
                }
            })
            .collect();
        details(self.count, ROW as f32, columns, |_: &Sheet, row, column| {
            text(format!("{row}·{column}")).into()
        })
        .striped()
        .sorted(self.sort.0, self.sort.1)
        .on_sort(|app: &mut Sheet, column| {
            app.sort = match app.sort {
                (sorted, SortOrder::Ascending) if sorted == column => {
                    (column, SortOrder::Descending)
                }
                _ => (column, SortOrder::Ascending),
            };
        })
        .on_reorder(|app: &mut Sheet, from, to| {
            let title = app.titles.remove(from);
            app.titles.insert(to, title);
        })
        .on_resize(|app: &mut Sheet, widths| {
            app.widths = widths.to_vec();
            app.grow = false;
        })
        .on_resized(|app: &mut Sheet, widths| app.kept.push(widths.to_vec()))
        .selection(self.selection.clone())
        .on_select(|app: &mut Sheet, selection| app.selection = selection)
        .into()
    }
}

fn sheet(widths: [f32; 3]) -> Harness<Sheet> {
    let mut harness = Harness::new(
        Sheet {
            count: 50,
            titles: vec!["名称", "大小", "时间"],
            widths: widths.to_vec(),
            grow: true,
            sort: (0, SortOrder::Ascending),
            selection: Selection::default(),
            kept: Vec::new(),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness
}

/// 列头里 `x` 那一列的标题字的范围。
fn title_at(harness: &Harness<Sheet>, x: f64) -> Rect {
    harness.bounds_at(x, HEADER / 2.0)
}

/// 屏幕上第 `line` 行（列头下面数）`x` 那一格的字的范围。
fn cell_at(harness: &Harness<Sheet>, x: f64, line: usize) -> Rect {
    harness.bounds_at(x, HEADER + ROW * line as f64 + ROW / 2.0)
}

fn selected(harness: &Harness<Sheet>) -> Vec<usize> {
    harness.runtime.app().selection.iter().collect()
}

#[test]
fn rows_line_up_with_the_titles_and_the_header_stays_put_without_repainting() {
    // 看得见的 406 宽，各列加起来 350：名称列分到多的 56，各列 0..206、206..286、286..406。
    let mut harness = sheet([150.0, 80.0, 120.0]);
    assert_eq!(title_at(&harness, 10.0).x, 8, "名称靠左，离列边一个内边距");
    assert_eq!(cell_at(&harness, 10.0, 0).x, 8);
    assert_eq!(title_at(&harness, 274.0).right(), 278, "大小靠右");
    assert_eq!(cell_at(&harness, 274.0, 0).right(), 278);
    assert_eq!(
        title_at(&harness, 298.0).x,
        294,
        "时间从名称、大小两列后面起"
    );
    assert_eq!(cell_at(&harness, 298.0, 0).x, 294);

    let title = title_at(&harness, 10.0);
    harness.wheel(200.0, 150.0, 1.0);
    let header = Rect::new(0, 0, WIDTH as i32 - GUTTER as i32, HEADER as i32);
    for _ in 0..60 {
        harness.frame();
        let repainted = harness.repainted();
        assert!(
            repainted
                .rects()
                .iter()
                .all(|rect| !rect.intersects(header)),
            "竖着滚时只挪列头下面那块，列头不重画：{repainted:?}"
        );
    }
    harness.settle();
    assert_eq!(title_at(&harness, 10.0), title, "列头不跟着竖着滚");
    harness.click(100.0, HEADER + 5.0);
    harness.settle();
    assert_eq!(
        selected(&harness),
        [3],
        "滚了三行，列头下面紧挨着的是第 3 行"
    );
}

#[test]
fn presses_on_the_header_never_reach_the_rows_under_it() {
    let mut harness = sheet([150.0, 80.0, 120.0]);
    harness.wheel(200.0, 150.0, 1.0);
    harness.settle();
    harness.click(100.0, HEADER + 5.0);
    harness.settle();
    assert_eq!(selected(&harness), [3]);
    // 右键点在列头上（底下压着滚上去的第 2 行）：选中不变，也不清空。
    for event in [
        InputEvent::PointerPressed {
            x: 100.0,
            y: HEADER - 5.0,
            button: PointerButton::Secondary,
        },
        InputEvent::PointerReleased {
            x: 100.0,
            y: HEADER - 5.0,
            button: PointerButton::Secondary,
        },
    ] {
        harness.send(event);
    }
    harness.settle();
    assert_eq!(selected(&harness), [3]);
}

#[test]
fn clicking_a_title_sorts_by_it_and_clicking_again_flips_the_arrow() {
    let mut harness = sheet([150.0, 80.0, 120.0]);
    harness.click(300.0, HEADER / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().sort, (2, SortOrder::Ascending));
    // 箭头在字右边 5..13：从小到大时尖朝上（尖在中线上面 2.25），从大到小时朝下。
    let tip = |harness: &Harness<Sheet>, y: i32| {
        let title = title_at(harness, 298.0);
        let x = title.right() + 9;
        harness.pixel(x, y) != harness.pixel(x + 21, y)
    };
    assert!(tip(&harness, 13), "尖朝上");
    assert!(!tip(&harness, 18));
    harness.click(300.0, HEADER / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().sort, (2, SortOrder::Descending));
    assert!(tip(&harness, 18), "翻过去尖朝下");
    assert!(!tip(&harness, 13));
    let name = title_at(&harness, 10.0);
    let x = name.right() + 9;
    assert_eq!(
        harness.pixel(x, 13),
        harness.pixel(x + 21, 13),
        "不再按名称排，那边的箭头淡掉了"
    );
}

#[test]
fn dragging_a_divider_moves_that_edge_with_the_pointer_and_stops_at_the_minimum() {
    let mut harness = sheet([150.0, 80.0, 120.0]);
    // 大小、时间两列的交界在 286。
    harness.send(InputEvent::PointerMoved { x: 286.0, y: 16.0 });
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::ColumnResize
    );
    harness.send(InputEvent::PointerPressed {
        x: 286.0,
        y: 16.0,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerMoved { x: 316.0, y: 16.0 });
    harness.settle();
    assert_eq!(
        harness.runtime.app().widths,
        [206.0, 110.0, 120.0],
        "名称列按排出来的宽报，大小列跟着指针宽了 30"
    );
    assert_eq!(title_at(&harness, 330.0).x, 324, "交界跟着指针到了 316");
    assert_eq!(cell_at(&harness, 330.0, 0).x, 324, "行跟着列头");
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::ColumnResize,
        "拖的时候光标不变"
    );
    harness.send(InputEvent::PointerMoved { x: 100.0, y: 16.0 });
    harness.send(InputEvent::PointerReleased {
        x: 100.0,
        y: 16.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(
        harness.runtime.app().widths,
        [206.0, 48.0, 120.0],
        "最窄 48"
    );
    assert_eq!(
        harness.runtime.app().kept,
        vec![vec![206.0, 48.0, 120.0]],
        "松开时报一次最后的宽"
    );
}

#[test]
fn columns_wider_than_the_list_scroll_sideways_with_the_header() {
    // 各列加起来 500，看得见的 406：能往右滚 94。
    let mut harness = sheet([300.0, 80.0, 120.0]);
    let top = title_at(&harness, 392.0).y;
    assert_eq!(title_at(&harness, 392.0).x, 388);
    harness.send(InputEvent::Scroll {
        x: 100.0,
        y: 100.0,
        axis: Axis::Horizontal,
        delta: ScrollDelta::Steps(1.0),
    });
    harness.settle();
    // 一格滚三行那么远（84）。
    assert_eq!(title_at(&harness, 308.0).x, 304, "列头跟着横着滚");
    assert_eq!(cell_at(&harness, 308.0, 0).x, 304);
    assert_eq!(title_at(&harness, 308.0).y, top, "不跟着竖着走");

    // 按着 Shift 转滚轮也是横着滚，滚到头停住。
    harness.send(InputEvent::Modifiers(Modifiers {
        shift: true,
        ..Modifiers::default()
    }));
    harness.wheel(100.0, 100.0, 1.0);
    harness.settle();
    harness.send(InputEvent::Modifiers(Modifiers::default()));
    assert_eq!(title_at(&harness, 298.0).x, 294);
    assert_eq!(cell_at(&harness, 298.0, 0).x, 294);

    // 竖着滚到底：最后一行停在横着的滚动条上面。
    harness.wheel(100.0, 100.0, 40.0);
    harness.settle();
    harness.click(100.0, f64::from(HEIGHT) - GUTTER - 2.0);
    harness.settle();
    assert_eq!(selected(&harness), [49]);
}

/// 各列放得下、不用横着滚：最后一行一直排到底边，底下不留横滚动条那一条（留着就把它盖掉半截）。
#[test]
fn the_last_row_reaches_the_bottom_edge_when_the_columns_fit() {
    let mut harness = sheet([150.0, 80.0, 120.0]);
    harness.wheel(100.0, 100.0, 40.0);
    harness.settle();
    let last = harness.bounds_at(100.0, f64::from(HEIGHT) - 2.0);
    assert_eq!(last.bottom(), HEIGHT as i32);
    harness.click(100.0, f64::from(HEIGHT) - 2.0);
    harness.settle();
    assert_eq!(selected(&harness), [49]);
}

/// 列头上按右键开列头自己的菜单（哪几列显示），不落到列表外面包着的菜单上；行上按右键照旧是外面那个。
#[test]
fn a_right_click_on_the_header_opens_the_header_menu_not_the_rows_one() {
    use std::cell::Cell;

    #[derive(Default)]
    struct Menus {
        /// 最后开的是哪个菜单。
        opened: Cell<Option<&'static str>>,
    }
    impl App for Menus {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let columns = vec![Column::new("名称", 200.0), Column::new("大小", 100.0)];
            let list = details(5, ROW as f32, columns, |_: &Menus, row, column| {
                text(format!("{row}·{column}")).into()
            })
            .header_menu(|app: &Menus| {
                app.opened.set(Some("列头"));
                vec![crate::menu_item("大小")]
            });
            crate::context_menu(list, |app: &Menus| {
                app.opened.set(Some("文件"));
                vec![crate::menu_item("打开")]
            })
            .into()
        }
    }
    let mut harness = Harness::new(Menus::default(), WIDTH, HEIGHT);
    harness.settle();
    // 包着菜单的列头照样钉在上面画出来，不被当成跟着滚的内容裁掉。
    let background = harness.pixel(WIDTH as i32 - 30, 2);
    let titled =
        (0..120).any(|x| (4..HEADER as i32 - 4).any(|y| harness.pixel(x, y) != background));
    assert!(titled, "列头的标题画出来了");
    let right_click = |harness: &mut Harness<Menus>, y: f64| {
        harness.point_at(None, 50.0, y);
        for pressed in [true, false] {
            let button = PointerButton::Secondary;
            harness.send(match pressed {
                true => InputEvent::PointerPressed { x: 50.0, y, button },
                false => InputEvent::PointerReleased { x: 50.0, y, button },
            });
        }
        harness.settle();
        harness.runtime.app().opened.take()
    };
    assert_eq!(right_click(&mut harness, HEADER / 2.0), Some("列头"));
    harness.send(InputEvent::Key(tondo::KeyInput {
        key: tondo::Key::Escape,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    assert_eq!(right_click(&mut harness, HEADER + ROW * 1.5), Some("文件"));
}

/// 按住标题拖开换列的先后，不换排序；没拖开的那一下照旧是点。
#[test]
fn dragging_a_title_moves_the_column_without_sorting() {
    // 各列 0..206、206..286、286..406。
    let mut harness = sheet([150.0, 80.0, 120.0]);
    let button = PointerButton::Primary;
    let y = HEADER / 2.0;
    harness.send(InputEvent::PointerMoved { x: 350.0, y });
    harness.send(InputEvent::PointerPressed {
        x: 350.0,
        y,
        button,
    });
    for step in 1..=10 {
        let x = 350.0 - 31.0 * f64::from(step);
        harness.send(InputEvent::PointerMoved { x, y });
        harness.frame();
    }
    harness.send(InputEvent::PointerReleased { x: 40.0, y, button });
    harness.settle();
    assert_eq!(harness.runtime.app().titles, ["时间", "名称", "大小"]);
    assert_eq!(harness.runtime.app().sort, (0, SortOrder::Ascending));

    harness.send(InputEvent::PointerPressed { x: 40.0, y, button });
    harness.send(InputEvent::PointerMoved { x: 41.0, y });
    harness.send(InputEvent::PointerReleased { x: 41.0, y, button });
    harness.settle();
    assert_eq!(harness.runtime.app().titles, ["时间", "名称", "大小"]);
    assert_eq!(harness.runtime.app().sort, (0, SortOrder::Descending));
}

/// 条纹是位置的，不是条目的：插进来一项，原来的条纹一条都不挪；最后一项下面没有。
#[test]
fn stripes_stay_where_they_are_when_rows_come_and_go() {
    let mut harness = sheet([150.0, 80.0, 120.0]);
    // 最右边那一列没有字的地方，一行取一点。
    let shades = |harness: &mut Harness<Sheet>, count: usize| -> Vec<bool> {
        harness.change(|app| app.count = count);
        harness.settle();
        let at = |row: i32| harness.pixel(401, (HEADER + ROW * (f64::from(row) + 0.5)) as i32);
        (0..6).map(|row| at(row) != at(0)).collect()
    };
    assert_eq!(
        shades(&mut harness, 3),
        [false, true, false, false, false, false]
    );
    assert_eq!(
        shades(&mut harness, 4),
        [false, true, false, true, false, false]
    );
}

/// 选中的底淡入淡出时，底下的条纹跟着一点点露出来、盖住：那一格的颜色一直在条纹色和选中色之间，不先变成没有条纹的
/// 底、淡完再跳出来。
#[test]
fn a_stripe_shows_through_while_the_selection_over_it_fades() {
    let mut harness = sheet([150.0, 80.0, 120.0]);
    // 第二行有条纹；取没有字的地方。
    let striped = |harness: &Harness<Sheet>| harness.pixel(401, (HEADER + ROW * 1.5) as i32);
    let plain = striped(&harness);
    harness.change(|app| app.selection = Selection::only(1));
    harness.settle();
    let chosen = striped(&harness);
    assert_ne!(plain, chosen);
    for selection in [Selection::default(), Selection::only(1)] {
        harness.change(|app| app.selection = selection);
        let mut frames = 0;
        while harness.wants_frame() && frames < 120 {
            harness.frame();
            let now = striped(&harness);
            for ((now, plain), chosen) in now.into_iter().zip(plain).zip(chosen) {
                let between =
                    plain.min(chosen).saturating_sub(1)..=plain.max(chosen).saturating_add(1);
                assert!(
                    between.contains(&now),
                    "第 {frames} 帧：{now} 不在 {between:?}"
                );
            }
            frames += 1;
        }
        assert!(frames > 3, "淡入淡出，不是一下子换");
    }
}

/// 列头拖到一半按 Esc：各列回到原位，松手不换先后，也不算点了它（不换排序）。
#[test]
fn escape_puts_a_dragged_title_back() {
    let mut harness = sheet([150.0, 80.0, 120.0]);
    let (button, y) = (PointerButton::Primary, HEADER / 2.0);
    let resting = title_at(&harness, 298.0);
    let x = 350.0;
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed { x, y, button });
    harness.send(InputEvent::PointerMoved { x: 40.0, y });
    harness.settle();
    assert_ne!(title_at(&harness, 298.0), resting);
    harness.escape();
    assert_eq!(title_at(&harness, 298.0), resting);
    harness.send(InputEvent::PointerReleased { x: 40.0, y, button });
    harness.settle();
    assert_eq!(harness.runtime.app().titles, ["名称", "大小", "时间"]);
    assert_eq!(harness.runtime.app().sort, (0, SortOrder::Ascending));
}
