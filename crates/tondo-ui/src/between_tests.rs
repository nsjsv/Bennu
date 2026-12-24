//! 标题栏的一条（[`crate::between`]）：标题在整条的正中，碰到两头的按钮就挪开，再长就省略，从不压上去。

use tondo::Rect;

use super::harness::Harness;
use crate::{between, space, text, App, Element, WindowId, MAIN_WINDOW};

const WIDTH: i32 = 400;
/// 左边一个按钮、右边三个按钮那么宽。
const LEFT: i32 = 40;
const RIGHT: i32 = 120;

struct Header {
    title: String,
}

impl App for Header {
    fn view(&self, _window: WindowId) -> Element<Self> {
        between(
            space(LEFT, 36),
            text(self.title.as_str()).elide_middle(),
            space(RIGHT, 36),
        )
        .gap(8.0)
        .height(48)
        .into()
    }
}

fn title(of: &str) -> Rect {
    let title = of.to_owned();
    let mut harness = Harness::new(Header { title }, WIDTH as u32, 48);
    harness.settle();
    harness.runtime.bounds_of::<crate::Text>(MAIN_WINDOW)[0]
}

#[test]
fn a_title_is_centered_until_it_would_touch_the_buttons() {
    let short = title("歌");
    assert!((short.x + short.right() - WIDTH).abs() <= 1, "{short:?}");

    // 正中会碰到右边的按钮：往左挪，整个还看得见。
    let nudged = title("一首名字有点长的歌曲.flac");
    assert_eq!(nudged.right(), WIDTH - RIGHT - 8, "{nudged:?}");
    assert!(nudged.x > LEFT + 8);

    let long = title(&"很长的名字".repeat(20));
    assert_eq!((long.x, long.right()), (LEFT + 8, WIDTH - RIGHT - 8));
}
