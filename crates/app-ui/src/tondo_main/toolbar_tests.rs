use std::time::{Duration, Instant};

use tondo::{Application, Canvas, Damage, FrameContext, InputEvent, PointerButton, Size};
use tondo_ui::{Runtime, TextInput, MAIN_WINDOW};

use super::*;
use crate::tondo_main::preview_window::tests::shell;

/// 地址栏占剩下的地方，不挤右边的：平时是一段段的路径，改字时是输入框，搜索框都还是那么宽、在它右边。
#[test]
fn the_address_bar_only_takes_the_room_the_others_leave() {
    let mut runtime = Runtime::new(shell());
    let size = Size {
        width: 1400,
        height: 700,
    };
    runtime.configure(MAIN_WINDOW, size, 1.0);
    let mut canvas = Canvas::new(size.width, size.height);
    let now = Instant::now();
    let mut fields = |runtime: &mut Runtime<MainShell>, at: u64| {
        let context = FrameContext {
            now: now + Duration::from_secs(at),
            previous_frame: Duration::ZERO,
        };
        runtime.paint(MAIN_WINDOW, context, &mut canvas, &mut Damage::default());
        runtime.bounds_of::<TextInput<MainShell>>(MAIN_WINDOW)
    };
    let shown = fields(&mut runtime, 0);
    let [search] = shown[..] else {
        panic!("平时只有搜索框一个输入框：{shown:?}");
    };
    assert_eq!(search.width, SEARCH_INPUT_WIDTH as i32);

    // 路径后面的空白处按一下就能改字。
    let (x, y) = (
        f64::from(search.x - 40),
        f64::from(search.y + search.height / 2),
    );
    let button = PointerButton::Primary;
    for event in [
        InputEvent::PointerMoved { x, y },
        InputEvent::PointerPressed { x, y, button },
        InputEvent::PointerReleased { x, y, button },
    ] {
        runtime.input(MAIN_WINDOW, event, &mut Default::default());
    }
    let editing = fields(&mut runtime, 1);
    let [address, beside] = editing[..] else {
        panic!("改字时多一个地址框：{editing:?}");
    };
    assert_eq!(beside, search, "搜索框没动");
    assert_eq!(
        address.right() + 4,
        search.x,
        "一直到搜索框边上：{address:?}"
    );
}
