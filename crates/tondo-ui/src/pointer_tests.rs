//! 应用定的指针样子：指针在那块上时是它，里面自己有样子的控件（输入框）照控件的，状态变了不用挪指针就换。

use tondo::{Application, InputEvent, PointerShape};

use super::harness::Harness;
use crate::{
    button, column, fill, list, space, text, text_input, with_pointer, App, Element, Handle,
    WindowId, MAIN_WINDOW,
};

struct Busy {
    loading: bool,
    handle: Option<Handle<Busy>>,
}

impl App for Busy {
    fn started(&mut self, handle: Handle<Self>) {
        self.handle = Some(handle);
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let shape = match self.loading {
            true => PointerShape::Progress,
            false => PointerShape::Grab,
        };
        with_pointer(
            shape,
            column![
                space(fill(), 60),
                text_input("").on_change(|_: &mut Busy, _| {})
            ],
        )
        .into()
    }
}

#[test]
fn an_area_shows_the_shape_the_app_picks_and_inner_controls_keep_theirs() {
    let busy = Busy {
        loading: true,
        handle: None,
    };
    let mut harness = Harness::new(busy, 300, 200);
    harness.settle();
    harness.send(InputEvent::PointerMoved { x: 100.0, y: 20.0 });
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::Progress
    );
    // 读完了：应用换了样子，指针没动也跟着换（平台每处理完一件事都重新问）。
    let handle = harness.runtime.app().handle.clone().expect("开始跑时给了");
    handle.update(|app: &mut Busy| app.loading = false);
    harness.runtime.woken();
    harness.settle();
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::Grab
    );
    let input = harness
        .runtime
        .bounds_of::<crate::TextInput<Busy>>(MAIN_WINDOW)[0];
    harness.send(InputEvent::PointerMoved {
        x: f64::from(input.x + 10),
        y: f64::from(input.y + input.height / 2),
    });
    assert_eq!(
        harness.runtime.pointer_shape(MAIN_WINDOW),
        PointerShape::Text
    );
}

/// 能点的和点不了的按钮、一个五行的列表（第三行只给人看）。
struct Clickables;

impl App for Clickables {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            button("能点").on_press(|_: &mut Clickables| {}),
            button("点不了"),
            list(5, 30.0, |_: &Clickables, index| text(format!("{index}"))
                .into())
            .on_select(|_: &mut Clickables, _| {})
            .inert([2..3])
            .height(200),
        ]
        .into()
    }
}

#[test]
fn whatever_can_be_clicked_shows_the_hand_and_nothing_else_does() {
    let mut harness = Harness::new(Clickables, 300, 400);
    harness.settle();
    let buttons = harness
        .runtime
        .bounds_of::<crate::Button<Clickables>>(MAIN_WINDOW);
    let list = harness
        .runtime
        .bounds_of::<crate::List<Clickables>>(MAIN_WINDOW)[0];
    let mut shape_at = |x: i32, y: i32| {
        harness.send(InputEvent::PointerMoved {
            x: f64::from(x),
            y: f64::from(y),
        });
        harness.runtime.pointer_shape(MAIN_WINDOW)
    };
    let mut over_button = |index: usize| {
        let button = buttons[index];
        shape_at(button.x + 5, button.y + button.height / 2)
    };
    assert_eq!(over_button(0), PointerShape::Pointer);
    assert_eq!(over_button(1), PointerShape::Default, "点不了的");
    let mut over_row = |row: i32| shape_at(list.x + 20, list.y + 30 * row + 15);
    assert_eq!(over_row(1), PointerShape::Pointer);
    assert_eq!(over_row(2), PointerShape::Default, "只给人看的一行");
    assert_eq!(over_row(5), PointerShape::Default, "列表下面空着的地方");
}

/// 设置里关了手形：能点的是箭头，链接还是手形。
struct Arrows;

impl App for Arrows {
    fn theme(&self) -> crate::Theme {
        crate::Theme {
            clickable_pointer: PointerShape::Default,
            ..crate::Theme::dark()
        }
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            button("能点").on_press(|_: &mut Arrows| {}),
            crate::with_pointer(PointerShape::Link, text("链接")),
        ]
        .into()
    }
}

#[test]
fn with_the_hand_turned_off_only_links_show_it() {
    let mut harness = Harness::new(Arrows, 300, 100);
    harness.settle();
    let button = harness
        .runtime
        .bounds_of::<crate::Button<Arrows>>(MAIN_WINDOW)[0];
    let mut shape_at = |y: i32| {
        harness.send(InputEvent::PointerMoved {
            x: 10.0,
            y: f64::from(y),
        });
        harness.runtime.pointer_shape(MAIN_WINDOW)
    };
    assert_eq!(shape_at(button.y + 5), PointerShape::Default);
    assert_eq!(shape_at(button.bottom() + 5), PointerShape::Link);
}
