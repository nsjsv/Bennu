//! 忙着的图标按钮（刷新这一轮还没完）：图标一直转、点不了；忙完了转到正位停下，和没忙过的一模一样。每一帧
//! 照样核对两条不变量（见 [`super::harness`]）。

use super::harness::Harness;
use crate::{column, icon_button, App, Element, Icon, WindowId};

const WIDTH: u32 = 80;
const HEIGHT: u32 = 60;

struct Refresher {
    busy: bool,
    pressed: usize,
}

impl App for Refresher {
    fn view(&self, _window: WindowId) -> Element<Self> {
        // 放大镜不对称：转没转看得出来。
        let button = icon_button(Icon::Search);
        let button = match self.busy {
            true => button.busy(),
            false => button.on_press(|app: &mut Refresher| app.pressed += 1),
        };
        column![button].padding(10.0).into()
    }
}

fn refresher(busy: bool) -> Harness<Refresher> {
    Harness::new(Refresher { busy, pressed: 0 }, WIDTH, HEIGHT)
}

fn picture(harness: &Harness<Refresher>) -> Vec<[u8; 4]> {
    (0..HEIGHT as i32)
        .flat_map(|y| (0..WIDTH as i32).map(move |x| (x, y)))
        .map(|(x, y)| harness.pixel(x, y))
        .collect()
}

#[test]
fn a_busy_button_spins_until_the_work_is_done_and_rests_upright() {
    let mut idle = refresher(false);
    idle.settle();
    let upright = picture(&idle);

    let mut busy = refresher(true);
    busy.frames(10);
    assert!(busy.wants_frame(), "忙着一直转");
    assert_ne!(picture(&busy), upright, "图标转过去了");
    busy.click(26.0, 26.0);
    busy.point_at(None, 70.0, 50.0);
    assert_eq!(busy.runtime.common.app.pressed, 0, "忙着点不了");

    busy.change(|app| app.busy = false);
    busy.frames(1);
    assert!(busy.wants_frame(), "忙完了接着转到正位");
    assert_ne!(picture(&busy), upright);
    busy.settle();
    assert_eq!(picture(&busy), upright, "停在正位，和没忙过一样");
}
