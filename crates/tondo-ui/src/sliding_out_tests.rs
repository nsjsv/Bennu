//! 撑开、收起的几种（[`crate::gathering`]、[`crate::unfold`]、[`crate::reveal`]、[`crate::reorder`]、[`crate::reorder_row`]）里面有画到自己
//! 范围外面的东西（输入框的圈、影子、悬停底）时：只有还没出来的那一头看不见，撑到底以后什么都不缺。

use tondo::{Application, Size};

use super::harness::Harness;
use crate::{
    column, container, gathering, reorder, reorder_row, reveal, row, space, text_input, unfold,
    App, Element, TextInput, WindowId, MAIN_WINDOW,
};

#[derive(Clone, Copy, Debug)]
enum Way {
    Gathering,
    Unfold,
    Reveal,
    Reorder,
    ReorderRow,
}

struct Form {
    way: Way,
    shown: bool,
}

/// 一直带着警示圈的输入框：圈画在框外面。连同下面一条，高和宽都不是整像素，撑到底和差半个像素分不清。
fn ringed() -> Element<Form> {
    let input = text_input("").invalid(true).width(80.3);
    column![input, space(1.0, 10.3)].into()
}

impl App for Form {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let first = || Element::from(space(80.0, 30.0));
        let ringed = self.shown.then(|| ringed().key("框"));
        let both = |ringed: Option<Element<Self>>| std::iter::once(first()).chain(ringed).collect();
        let shown: Element<Self> = match self.way {
            Way::Gathering => gathering(both(ringed)).gap(10.0).into(),
            Way::Unfold => column![first(), unfold(ringed).gap(10.0)].into(),
            Way::Reveal => row![first(), reveal(ringed).gap(10.0)].into(),
            Way::Reorder => reorder(both(ringed)).gap(10.0).into(),
            Way::ReorderRow => reorder_row(both(ringed)).gap(10.0).into(),
        };
        container(shown).padding(20.0).into()
    }
}

const WAYS: [Way; 5] = [
    Way::Gathering,
    Way::Unfold,
    Way::Reveal,
    Way::Reorder,
    Way::ReorderRow,
];

const WINDOW: Size = Size {
    width: 400,
    height: 240,
};

fn harness(way: Way, scale: f64) -> Harness<Form> {
    let form = Form { way, shown: false };
    let mut harness = Harness::new(form, WINDOW.width, WINDOW.height);
    harness.runtime.configure(MAIN_WINDOW, WINDOW, scale);
    harness.settle();
    harness
}

/// 贴着框外面的四点（左、上、右、下）画着圈没有。
fn ring(harness: &Harness<Form>) -> [bool; 4] {
    let input = harness.runtime.bounds_of::<TextInput<Form>>(MAIN_WINDOW)[0];
    let (x, y) = (input.x + input.width / 3, input.y + input.height / 2);
    let around = [
        (input.x - 1, y),
        (x, input.y - 1),
        (input.right(), y),
        (x, input.bottom()),
    ];
    around.map(|(x, y)| harness.pixel(x, y) != harness.pixel(1, 1))
}

#[test]
fn nothing_is_cut_off_once_it_is_all_out() {
    for way in WAYS {
        for scale in [1.0, 1.25, 1.5] {
            let mut harness = harness(way, scale);
            harness.change(|form| form.shown = true);
            harness.settle();
            assert_eq!(ring(&harness), [true; 4], "{way:?}，缩放 {scale}");
        }
    }
}

/// 竖着出来的一行行看左边那道圈，横着出来的一列列看上边那道：框露到哪，圈就跟到哪。圆角弯着的几个像素不看。
#[test]
fn halfway_out_only_the_end_still_hidden_is_missing() {
    const CORNER: i32 = 10;
    for way in WAYS {
        let mut harness = harness(way, 1.0);
        harness.change(|form| form.shown = true);
        let mut halfway = 0;
        while harness.wants_frame() {
            harness.frame();
            let input = harness.runtime.bounds_of::<TextInput<Form>>(MAIN_WINDOW)[0];
            let painted = |(x, y): (i32, i32)| harness.pixel(x, y) != harness.pixel(1, 1);
            let beside: Vec<[(i32, i32); 2]> = match way {
                Way::Gathering | Way::Unfold | Way::Reorder => (CORNER..input.height - CORNER)
                    .map(|row| [(input.x, input.y + row), (input.x - 1, input.y + row)])
                    .collect(),
                Way::Reveal | Way::ReorderRow => (CORNER..input.width - CORNER)
                    .map(|along| [(input.x + along, input.y), (input.x + along, input.y - 1)])
                    .collect(),
            };
            let out = beside.iter().filter(|[inside, _]| painted(*inside));
            halfway += usize::from((1..beside.len()).contains(&out.clone().count()));
            assert!(out.clone().all(|[_, ring]| painted(*ring)), "{way:?}");
        }
        assert!(halfway > 0, "{way:?} 没有露出一半的时候");
    }
}
