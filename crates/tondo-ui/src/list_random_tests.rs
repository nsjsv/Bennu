//! 列表里的东西随便变：拿走几个不挨着的、拿走一段、放回来、换顺序、展开收起文件夹、换显示方式，滚着、拉着窗口，有时
//! 不等画完就再变一次（读目录和做完操作的刷新常常前后脚到）。逐帧核对照样过（见 [`super::harness`]），停下以后
//! 和新开一个窗口看到的一模一样。

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::InputEvent;

use super::harness::Harness;
use crate::{grid, list, text, wall, App, Branch, Element, Fold, Selection, WindowId};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Rows,
    Tree,
    Grid,
    Groups,
    Wall,
}

/// 编号是十的倍数的是文件夹，后面九个号是它里面的。
fn is_folder(id: u32) -> bool {
    id.is_multiple_of(10)
}

#[derive(Clone)]
struct Files {
    ids: Rc<Vec<u32>>,
    shape: Shape,
    /// 照片墙各项的长宽比；一部分还不知道，当成方的。
    photos: Rc<[f32]>,
    unknown: u32,
    selection: Selection,
    animated: bool,
}

fn photos(ids: &[u32], unknown: u32) -> Rc<[f32]> {
    let shape = |id: &u32| match id % 7 == unknown {
        true => 1.0,
        false => [1.5, 0.7, 1.0, 2.2, 0.5][(id / 10 + id) as usize % 5],
    };
    ids.iter().map(shape).collect()
}

impl App for Files {
    fn animations(&self) -> bool {
        self.animated
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let count = self.ids.len();
        let name = |app: &Files, index: usize| text(format!("文件 {}", app.ids[index])).into();
        let items = match self.shape {
            Shape::Rows | Shape::Tree => list(count, 26.0, name),
            Shape::Grid | Shape::Groups => grid(count, (80.0, 50.0), name),
            Shape::Wall => wall(70.0, Rc::clone(&self.photos), name),
        };
        let items = match self.shape {
            Shape::Rows | Shape::Grid | Shape::Wall => items,
            Shape::Groups => items.groups([("前", count / 3), ("后", count - count / 3)]),
            Shape::Tree => items.outline(
                |app: &Files, index| {
                    let id = app.ids[index];
                    let open = app
                        .ids
                        .get(index + 1)
                        .is_some_and(|next| next / 10 == id / 10);
                    Branch {
                        depth: usize::from(!is_folder(id)),
                        fold: match (is_folder(id), open) {
                            (false, _) => Fold::Leaf,
                            (true, true) => Fold::Open,
                            (true, false) => Fold::Closed,
                        },
                    }
                },
                |_, _| {},
            ),
        };
        let ids = Rc::clone(&self.ids);
        let positions: HashMap<u32, usize> = ids.iter().copied().zip(0..).collect();
        items
            .order(
                move |index| ids[index],
                move |id: &u32| positions.get(id).copied(),
            )
            .complete()
            .selection(self.selection.clone())
            .into()
    }
}

/// 每次一样的随机数。
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn one_in(&mut self, times: usize) -> bool {
        self.below(times) == 0
    }
}

fn change(files: &mut Files, dice: &mut Dice) {
    let mut ids = files.ids.to_vec();
    match dice.below(10) {
        0..=2 => ids.retain(|_| !dice.one_in(4)),
        3 if !ids.is_empty() => {
            let from = dice.below(ids.len());
            let to = (from + 1 + dice.below(8)).min(ids.len());
            ids.drain(from..to);
        }
        // 展开、收起一个文件夹。
        4..=5 if ids.iter().any(|id| is_folder(*id)) => {
            let folders: Vec<u32> = ids.iter().copied().filter(|id| is_folder(*id)).collect();
            let folder = folders[dice.below(folders.len())];
            let count = ids.len();
            ids.retain(|id| is_folder(*id) || id / 10 != folder / 10);
            if ids.len() == count {
                let at = ids
                    .iter()
                    .position(|id| *id == folder)
                    .expect("刚从里面挑的")
                    + 1;
                ids.splice(at..at, folder + 1..=folder + 1 + dice.below(9) as u32);
            }
        }
        6 => (1..ids.len())
            .rev()
            .for_each(|last| ids.swap(last, dice.below(last + 1))),
        7 if dice.one_in(3) => files.unknown = dice.below(8) as u32,
        7 => {
            let shapes = [
                Shape::Rows,
                Shape::Tree,
                Shape::Grid,
                Shape::Groups,
                Shape::Wall,
            ];
            files.shape = shapes[dice.below(shapes.len())];
        }
        8 if !ids.is_empty() => files.selection = Selection::only(dice.below(ids.len())),
        _ => {
            for id in 0..40 {
                if !ids.contains(&(id * 10)) && dice.one_in(3) {
                    ids.insert(dice.below(ids.len() + 1), id * 10);
                }
            }
        }
    }
    if files.selection.iter().any(|index| index >= ids.len()) {
        files.selection = Selection::default();
    }
    files.photos = photos(&ids, files.unknown);
    files.ids = Rc::new(ids);
}

/// 滚到顶、停下以后窗口里的样子。
fn resting(harness: &mut Harness<Files>) -> Vec<u8> {
    harness.settle();
    harness.wheel(100.0, 100.0, -1000.0);
    harness.settle();
    harness.send(InputEvent::PointerLeft);
    harness.settle();
    (0..HEIGHT as i32)
        .flat_map(|y| (0..WIDTH as i32 - 20).map(move |x| (x, y)))
        .flat_map(|(x, y)| harness.pixel(x, y))
        .collect()
}

/// 抓到过毛病的几遍：拿掉了的又要一次、换显示方式时多出来好多、滑块和内容正好挪得一样远、正收起时换成照片墙又一项不剩。
const CAUGHT: [u64; 7] = [14, 17, 1025, 1026, 2069, 5061, 900063];

/// 平时走 [`CAUGHT`] 和头几遍，`LIST_SECONDS=60` 连着走这么久，`LIST_SEED` 从第几遍起。
#[test]
fn however_the_list_changes_it_ends_up_like_a_new_one() {
    let lasting = std::env::var("LIST_SECONDS")
        .ok()
        .map(|seconds| Duration::from_secs(seconds.parse().expect("几秒")));
    let first: u64 = match std::env::var("LIST_SEED") {
        Ok(seed) => seed.parse().expect("第几遍"),
        Err(_) => 1,
    };
    let started = Instant::now();
    let going = |_: &u64| lasting.is_none_or(|lasting| started.elapsed() < lasting);
    let seeds = match lasting {
        Some(_) => first..=u64::MAX,
        None => first..=first + 9,
    };
    let done = CAUGHT
        .into_iter()
        .chain(seeds)
        .take_while(going)
        .map(walk)
        .count();
    tondo::set_reduced_motion(false);
    println!("走了 {done} 遍");
}

fn walk(seed: u64) {
    // 崩了时看得到是哪一遍。
    println!("LIST_SEED={seed}");
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let ids: Vec<u32> = (0..dice.below(40) as u32).map(|id| id * 10).collect();
    let files = Files {
        photos: photos(&ids, 0),
        unknown: 0,
        ids: Rc::new(ids),
        shape: Shape::Tree,
        selection: Selection::default(),
        animated: !dice.one_in(5),
    };
    let mut harness = Harness::new(files, WIDTH, HEIGHT);
    // 一半用一张画布、挪像素，一半几张轮着画。
    if seed.is_multiple_of(2) {
        harness = harness.taking_turns();
    }
    harness.settle();
    for _ in 0..12 {
        harness.change(|files| change(files, &mut dice));
        match dice.below(6) {
            // 来了输入就重新描述，不排版。
            0..=2 => harness.send(InputEvent::PointerMoved { x: 100.0, y: 100.0 }),
            3 => harness.wheel(100.0, 100.0, dice.below(9) as f64 - 4.0),
            4 => harness.settle(),
            _ => harness.frames(1 + dice.below(5)),
        }
    }
    let shown = resting(&mut harness);
    let files = harness.runtime.app().clone();
    let (ids, shape) = (Rc::clone(&files.ids), files.shape);
    let new = resting(&mut Harness::new(files, WIDTH, HEIGHT));
    assert!(shown == new, "第 {seed} 遍，{shape:?}，{ids:?}");
}
