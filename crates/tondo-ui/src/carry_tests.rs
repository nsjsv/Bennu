//! 按住拖着要放到别处的东西（[`crate::Gestures::carries`]）：经过的 [`crate::drop_row`] 报落在第几个后面，离开、
//! 放下时收到离开；跟着指针的影子（[`crate::see_through`]）不挡着。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{column, drop_row, gestures, layers, row, see_through, space, App, Element, WindowId};

#[derive(Default)]
struct Board {
    seen: Vec<String>,
    /// 影子画在哪（窗口坐标，逻辑像素）：按着拖时跟着指针。
    ghost: Option<(f32, f32)>,
}

impl App for Board {
    fn view(&self, _window: WindowId) -> Element<Self> {
        // 上面一排三块，每块 40 宽；下面是拖起来的那块。
        let slots = row(vec![
            space(40.0, 30.0).into(),
            space(40.0, 30.0).into(),
            space(40.0, 30.0).into(),
        ]);
        let bar = drop_row(slots, |app: &mut Board, before| {
            app.seen.push(format!("over {before}"));
        })
        .on_left(|app: &mut Board| app.seen.push("left".to_owned()));
        let source = gestures(space(40.0, 30.0))
            .carries()
            .in_window()
            .on_press(|app: &mut Board, x, y| app.ghost = Some((x, y)))
            .on_drag(|app: &mut Board, x, y| app.ghost = Some((x, y)))
            .on_release(|app: &mut Board| {
                app.ghost = None;
                app.seen.push("release".to_owned());
            });
        let window = column(vec![bar.into(), space(0.0, 40.0).into(), source.into()]);
        let ghost: Element<Board> = match self.ghost {
            // 挪到指针那里的那一圈空也要穿过去：它从窗口左上角一直铺到影子。
            Some((x, y)) => {
                see_through(crate::container(space(30.0, 20.0)).padding(crate::Edges {
                    left: x - 15.0,
                    top: y - 10.0,
                    ..crate::Edges::ZERO
                }))
            }
            None => space(0.0, 0.0).into(),
        };
        layers(vec![window.into(), ghost]).into()
    }
}

#[test]
fn a_carried_item_reports_where_it_would_land_and_leaves_after_the_release() {
    let mut harness = Harness::new(Board::default(), 200, 160);
    harness.settle();
    harness.send(InputEvent::PointerMoved { x: 20.0, y: 85.0 });
    harness.send(InputEvent::PointerPressed {
        x: 20.0,
        y: 85.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    // 第二块的中线在 60：指针在 70 是落在两块后面，影子就在指针底下也不挡。
    for x in [70.0, 10.0, 110.0] {
        harness.send(InputEvent::PointerMoved { x, y: 15.0 });
        harness.settle();
    }
    // 回到下面那块上：离开了这一排。再回来、松手：先松开，再离开。
    harness.send(InputEvent::PointerMoved { x: 20.0, y: 85.0 });
    harness.settle();
    harness.send(InputEvent::PointerMoved { x: 110.0, y: 15.0 });
    harness.settle();
    harness.send(InputEvent::PointerReleased {
        x: 110.0,
        y: 15.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(
        harness.runtime.app().seen,
        ["over 2", "over 0", "over 3", "left", "over 3", "release", "left"]
    );
}

#[test]
fn a_plain_drag_does_not_carry_anything() {
    let mut harness = Harness::new(Board::default(), 200, 160);
    harness.settle();
    // 不是按着拖起来的指针从这一排上过：不报。
    harness.send(InputEvent::PointerMoved { x: 70.0, y: 15.0 });
    harness.settle();
    assert!(harness.runtime.app().seen.is_empty());
}
