//! 两个并排的列表（分屏的两个窗格），焦点归应用说的那个：点进另一个时它拿到焦点并告诉应用，哪怕按的是它已经选中
//! 的那一项（选中没变、不会报选中）。

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{list, row, text, App, Element, Selection, WindowId};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 200;
const ROW: f64 = 24.0;

struct Panes {
    active: usize,
    selections: [Selection; 2],
}

impl App for Panes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let pane = |side: usize| -> Element<Self> {
            list(5, ROW as f32, |_: &Panes, index| {
                text(format!("第 {index} 项")).into()
            })
            .selection(self.selections[side].clone())
            .on_select(move |app: &mut Panes, selection| app.selections[side] = selection)
            .focused(self.active == side)
            .on_focus(move |app: &mut Panes, focused| {
                if focused {
                    app.active = side;
                }
            })
            .width(WIDTH as f32 / 2.0)
            .into()
        };
        row![pane(0), pane(1)].into()
    }
}

#[test]
fn pressing_the_selected_row_of_the_other_list_moves_the_focus_there() {
    let mut harness = Harness::new(
        Panes {
            active: 1,
            selections: [Selection::only(2), Selection::only(0)],
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness.click(20.0, ROW * 2.0 + ROW / 2.0);
    harness.settle();
    assert_eq!(harness.runtime.app().active, 0, "选中没变，焦点照样过来");
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Down,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.selections[0].cursor(), Some(3), "方向键归它");
    assert_eq!(app.selections[1].cursor(), Some(0), "另一个不动");
}

/// 指针在列表里换到另一项上时报一声，同一项上挪不报，离开列表报没有。
#[test]
fn the_list_tells_which_item_the_pointer_moved_onto() {
    struct Pointed {
        /// 应用要不要听（停靠栏开着跟悬停）：后来才要的也听得到。
        listens: bool,
        reports: Vec<Option<usize>>,
    }
    impl App for Pointed {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let list = list(5, ROW as f32, |_: &Pointed, index| {
                text(format!("第 {index} 项")).into()
            });
            match self.listens {
                true => list
                    .on_hover(|app: &mut Pointed, item| app.reports.push(item))
                    .into(),
                false => list.into(),
            }
        }
    }
    let mut harness = Harness::new(
        Pointed {
            listens: false,
            reports: Vec::new(),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness.change(|app| app.listens = true);
    harness.settle();
    for y in [ROW * 1.5, ROW * 1.6, ROW * 3.5] {
        harness.send(InputEvent::PointerMoved { x: 50.0, y });
    }
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    assert_eq!(harness.runtime.app().reports, [Some(1), Some(3), None]);
}
