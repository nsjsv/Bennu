//! 拖着滚动条时滑块旁边浮出来的那一小块（[`crate::List::scroll_says`]）。每一帧照样核对两条不变量（见
//! [`super::harness`]）。

use std::cell::Cell;
use std::rc::Rc;

use tondo::accesskit::Role;
use tondo::{Application, InputEvent, PointerButton};

use super::harness::Harness;
use crate::widgets::scroll_rail::Thumb;
use crate::{columnar, list, text, App, Element, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 420;
const HEIGHT: u32 = 300;
const ALL: usize = 5000;

struct Folder {
    columns: bool,
    asked: Rc<Cell<Option<usize>>>,
}

impl App for Folder {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let asked = Rc::clone(&self.asked);
        let item = |_: &Folder, index| text(format!("文件 {index}")).into();
        let items = match self.columns {
            true => columnar(ALL, (120.0, 28.0), item),
            false => list(ALL, 28.0, item),
        };
        let items = items.scroll_says(move |_, index| {
            asked.set(Some(index));
            Some(format!("第 {index} 项"))
        });
        items.complete().into()
    }
}

/// 拖着的时候说的就是和滑块一样高（横着的是一样靠右）的那一项，旁边浮出来一小块；没拖、松了手都没有，也不问。
#[test]
fn dragging_the_bar_says_what_lies_beside_the_thumb() {
    for columns in [false, true] {
        let asked = Rc::default();
        let folder = Folder {
            columns,
            asked: Rc::clone(&asked),
        };
        let mut harness = Harness::new(folder, WIDTH, HEIGHT);
        harness.settle();
        harness.wheel(100.0, 100.0, 5.0);
        harness.settle();
        assert_eq!(asked.get(), None, "没拖不说");

        let thumb = |harness: &Harness<Folder>| {
            let thumb = harness.runtime.bounds_of::<Thumb>(MAIN_WINDOW)[0];
            let (x, y) = (thumb.x + thumb.width / 2, thumb.y + thumb.height / 2);
            (thumb, x, y)
        };
        let (_, x, y) = thumb(&harness);
        let (x, y) = (f64::from(x), f64::from(y));
        harness.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Primary,
        });
        let (x, y) = match columns {
            true => (x + 150.0, y),
            false => (x, y + 120.0),
        };
        harness.send(InputEvent::PointerMoved { x, y });
        harness.settle();

        let (bounds, x, y) = thumb(&harness);
        let said = asked.get().expect("拖着就说");
        let tree = harness.runtime.accessibility_tree(MAIN_WINDOW);
        let beside = tree.nodes.iter().find_map(|(_, node)| {
            let area = node
                .bounds()
                .filter(|_| node.role() == Role::ListBoxOption)?;
            let reaches = match columns {
                true => area.x0 <= f64::from(x) && f64::from(x) <= area.x1 + 4.0,
                false => area.y0 <= f64::from(y) && f64::from(y) <= area.y1,
            };
            reaches.then(|| node.position_in_set().expect("列表里的都数得出第几个"))
        });
        let first = beside.expect("旁边有一项") - 1;
        assert!(
            (first..first + 12).contains(&said),
            "{said}，旁边是 {first}"
        );

        // 旁边那一小块：离滑块十来个像素的地方是它的底。
        let bubble = match columns {
            true => (x, bounds.y - 14),
            false => (bounds.x - 14, y),
        };
        let shown = harness.pixel(bubble.0, bubble.1);
        harness.send(InputEvent::PointerReleased {
            x: f64::from(x),
            y: f64::from(y),
            button: PointerButton::Primary,
        });
        asked.set(None);
        harness.settle();
        assert_ne!(harness.pixel(bubble.0, bubble.1), shown, "松手以后淡掉了");
        assert_eq!(asked.get(), None, "松了手不再问");
    }
}
