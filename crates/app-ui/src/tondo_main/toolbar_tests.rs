use std::time::{Duration, Instant};

use bennu_theme::window_controls::SidebarStyle;
use tondo::{Application, Canvas, Damage, FrameContext, InputEvent, PointerButton, Size};
use tondo_ui::{IconButton, Runtime, TextInput, MAIN_WINDOW};

use super::*;
use crate::tondo_main::preview_window::tests::{shell, shell_with};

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
        address.right() + TOP_GAP as i32,
        search.x,
        "一直到搜索框边上：{address:?}"
    );
}

/// 侧栏顶上的按钮和内容区顶栏的在一条线上：嵌入的一样高，悬浮的往下让了一截、顶上那条也矮了一截。
#[test]
fn sidebar_and_toolbar_buttons_share_a_middle_line_in_both_sidebar_styles() {
    for style in SidebarStyle::ALL {
        let mut config = crate::config::default_user_config();
        config.sidebar_style = style;
        let mut runtime = Runtime::new(shell_with(config));
        let size = Size {
            width: 1400,
            height: 700,
        };
        runtime.configure(MAIN_WINDOW, size, 1.0);
        let mut canvas = Canvas::new(size.width, size.height);
        let context = FrameContext {
            now: Instant::now(),
            previous_frame: Duration::ZERO,
        };
        runtime.paint(MAIN_WINDOW, context, &mut canvas, &mut Damage::default());
        let middle = HEADER_HEIGHT as i32 / 2;
        let bar: Vec<_> = runtime
            .bounds_of::<IconButton<MainShell>>(MAIN_WINDOW)
            .into_iter()
            .filter(|button| button.y < middle)
            .collect();
        assert!(bar.len() > 3, "{style:?}：{bar:?}");
        assert!(
            bar.iter()
                .all(|button| button.y + button.height / 2 == middle),
            "{style:?}：{bar:?}"
        );
    }
}
