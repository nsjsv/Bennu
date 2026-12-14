//! 应用定的指针样子：指针在那块上时是它，里面自己有样子的控件（输入框）照控件的，状态变了不用挪指针就换。

use tondo::{Application, InputEvent, PointerShape};

use super::harness::Harness;
use crate::{
    column, fill, space, text_input, with_pointer, App, Element, Handle, WindowId, MAIN_WINDOW,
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
