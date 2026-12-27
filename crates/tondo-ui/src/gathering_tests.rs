//! 竖着一列会多会少的东西（[`crate::gathering`]）和侧栏（[`crate::nav`]）：来了的、没了的都不跳，别的跟着让开、补上，走完只剩
//! 描述里的。每一帧照样核对两条不变量（见 [`super::harness`]）。

use super::harness::Harness;
use crate::widgets::nav::NavCaption;
use crate::{gathering, nav, space, App, Element, Icon, Space, Text, WindowId, MAIN_WINDOW};

const HEIGHT: i32 = 40;
const GAP: i32 = 10;

struct Cards {
    shown: Vec<u32>,
}

impl App for Cards {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let cards = self.shown.iter();
        let cards = cards.map(|card| Element::from(space(100.0, HEIGHT as f32)).key(card));
        gathering(cards.collect()).gap(GAP as f32).into()
    }
}

/// 一帧帧画到停，记下每一帧各个的顶。
fn frames<A: App>(
    harness: &mut Harness<A>,
    tops: impl Fn(&Harness<A>) -> Vec<i32>,
) -> Vec<Vec<i32>> {
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        frames.push(tops(harness));
    }
    frames
}

#[test]
fn what_comes_and_goes_in_a_gathering_pushes_the_rest_along() {
    let mut harness = Harness::new(
        Cards {
            shown: vec![1, 2, 3],
        },
        200,
        400,
    );
    harness.settle();
    let tops = |harness: &Harness<Cards>| -> Vec<i32> {
        let cards = harness.runtime.bounds_of::<Space>(MAIN_WINDOW);
        cards.iter().map(|card| card.y).collect()
    };
    let resting = |count: i32| -> Vec<i32> { (0..count).map(|at| at * (HEIGHT + GAP)).collect() };
    assert_eq!(tops(&harness), resting(3));
    for shown in [vec![1, 3], vec![1, 4, 3], vec![3], vec![5, 3]] {
        let count = shown.len() as i32;
        let before = *tops(&harness).last().expect("最后总有一张");
        harness.change(|app| app.shown = shown);
        let frames = frames(&mut harness, tops);
        let mut last: Vec<i32> = vec![before];
        last.extend(
            frames
                .iter()
                .map(|tops| *tops.last().expect("最后总有一张")),
        );
        let farthest = last.windows(2).map(|pair| (pair[1] - pair[0]).abs()).max();
        assert!(farthest < Some((HEIGHT + GAP) / 2), "{last:?}");
        assert_eq!(tops(&harness), resting(count));
    }
}

/// 侧栏的一组，小标题下面几行灰字，再下面是另一组。
struct Places {
    notes: usize,
}

impl App for Places {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let nothing = || std::iter::empty::<(&str, Icon, u32)>();
        let notes = 0..self.notes;
        let side = nav(0).section("甲", nothing());
        let side = notes.fold(side, |side, note| side.section_note(note.to_string()));
        side.section("乙", nothing()).into()
    }
}

/// 多出来的从上面那一行底下滑出来淡入，没了的收回去淡掉，下面的跟着让开、补上。
#[test]
fn sidebar_rows_fold_out_from_under_the_one_above() {
    let mut harness = Harness::new(Places { notes: 0 }, 300, 400);
    harness.settle();
    // 依次是第一组的小标题、灰字（正在收回去的也算）、第二组的小标题。
    let tops = |harness: &Harness<Places>| -> Vec<i32> {
        let mut rows = harness.runtime.bounds_of::<Text>(MAIN_WINDOW);
        let captions = harness.runtime.bounds_of::<NavCaption<Places>>(MAIN_WINDOW);
        rows.insert(0, captions[0]);
        rows.push(captions[1]);
        rows.iter().map(|row| row.y).collect()
    };
    let shades = |harness: &Harness<Places>| harness.runtime.opacities_of::<Text>(MAIN_WINDOW);
    let folded = tops(&harness);
    harness.change(|app| app.notes = 2);
    harness.frame();
    harness.frame();
    assert!(shades(&harness).iter().all(|shade| *shade < 1.0));
    let steady = |frames: &[Vec<i32>], row: usize| {
        let steps = frames
            .windows(2)
            .map(|pair| (pair[1][row] - pair[0][row]).abs());
        steps.max().expect("动了几帧") < 40
    };
    let out = frames(&mut harness, tops);
    assert!(steady(&out, 2) && steady(&out, 3), "{out:?}");
    let open = tops(&harness);
    assert!(open.windows(2).all(|pair| pair[1] > pair[0]), "{open:?}");
    assert_eq!(shades(&harness), [1.0; 2]);

    harness.change(|app| app.notes = 0);
    harness.frame();
    let back = frames(&mut harness, tops);
    let below: Vec<Vec<i32>> = back
        .iter()
        .map(|rows| rows[rows.len() - 1..].to_vec())
        .collect();
    assert!(steady(&below, 0), "{back:?}");
    assert_eq!(back[0].len(), 4, "没了的先留着淡掉");
    assert_eq!(tops(&harness), folded);
}
