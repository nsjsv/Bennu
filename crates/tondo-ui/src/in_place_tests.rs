//! 原地改名字：已经只选中它、再点一下字才开始，双击、拖走、按键都不算；框浮在字上，字对着字，跟着打的字变宽、折行。

use std::time::Duration;

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers, PointerButton, Rect, Transfer};

use super::harness::Harness;
use crate::widget::Layer;
use crate::{folded_input, grid, in_place, list, text, Align, App, Element, Selection, WindowId};

const WIDTH: u32 = 700;
const HEIGHT: u32 = 240;
const ROW: f64 = 40.0;
const MOST: f32 = 320.0;

struct Names {
    names: Vec<String>,
    selection: Selection,
    editing: Option<(usize, String)>,
    problem: Option<String>,
    opened: Vec<usize>,
    as_grid: bool,
}

impl Names {
    fn new() -> Self {
        Self {
            names: (0..40).map(|index| format!("name {index}.txt")).collect(),
            selection: Selection::default(),
            editing: None,
            problem: None,
            opened: Vec::new(),
            as_grid: false,
        }
    }

    fn name(&self, index: usize) -> Element<Self> {
        let align = match self.as_grid {
            true => Align::Center,
            false => Align::Start,
        };
        let name = in_place(text(self.names[index].as_str()))
            .align(align)
            .on_pressed_again(move |app: &mut Names| {
                app.editing = Some((index, app.names[index].clone()));
            });
        let Some((_, draft)) = self.editing.as_ref().filter(|(at, _)| *at == index) else {
            return name.into();
        };
        let input = folded_input(draft.as_str(), MOST)
            .focused(true)
            .on_change(|app: &mut Names, name| {
                app.editing.as_mut().expect("开着才打得进").1 = name;
            })
            .on_submit(|app: &mut Names| {
                let (index, name) = app.editing.take().expect("开着才交得了");
                app.names[index] = name;
            });
        name.editing(input, self.problem.clone()).into()
    }
}

impl App for Names {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let rows = match self.as_grid {
            true => grid(
                self.names.len(),
                (120.0, ROW as f32),
                |app: &Names, index| {
                    let name = app.name(index);
                    crate::column![name].align(Align::Center).into()
                },
            ),
            // 名字只占自己那么宽，右边是空处。
            false => list(self.names.len(), ROW as f32, |app: &Names, index| {
                crate::row![app.name(index)].into()
            }),
        };
        rows.selection(self.selection.clone())
            .on_select(|app: &mut Names, selection| app.selection = selection)
            .on_activate(|app: &mut Names, index| app.opened.push(index))
            .drag(|_, _| Transfer::Text("拖".into()))
            .focused(self.editing.is_none())
            .into()
    }
}

fn shown() -> Harness<Names> {
    let mut harness = Harness::new(Names::new(), WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn row_middle(index: usize) -> f64 {
    ROW * (index as f64 + 0.5)
}

/// 等过双击的间隔。
fn wait(harness: &mut Harness<Names>) {
    harness.settle();
    for _ in 0..4 {
        harness.now += Duration::from_millis(300);
        harness.frame();
    }
    harness.settle();
}

/// 点第 `index` 项的名字，再等过双击的间隔。
fn click_and_wait(harness: &mut Harness<Names>, index: usize) {
    harness.click(12.0, name_middle(harness, index));
    wait(harness);
}

/// 名字画在行的顶上，不在正中。
fn name_middle(harness: &Harness<Names>, index: usize) -> f64 {
    let bounds = harness.bounds_at(5.0, ROW * index as f64 + 3.0);
    f64::from(bounds.y) + f64::from(bounds.height) / 2.0
}

fn editor(harness: &Harness<Names>) -> Option<Rect> {
    let tree = harness.tree();
    let boxes = tree.collect(|widget| matches!(widget.layer(), Some(Layer::Over { .. })));
    boxes.first().map(|panel| tree.bounds(*panel))
}

fn type_text(harness: &mut Harness<Names>, typed: &str) {
    for letter in typed.chars() {
        harness.send(InputEvent::Key(KeyInput {
            key: Key::Other,
            text: Some(letter.to_string()),
            modifiers: Modifiers::default(),
        }));
    }
    harness.settle();
}

#[test]
fn pressing_the_name_of_the_only_selected_item_again_starts_editing_it() {
    let mut harness = shown();
    click_and_wait(&mut harness, 1);
    assert_eq!(harness.runtime.app().selection.cursor(), Some(1));
    assert!(harness.runtime.app().editing.is_none(), "头一下只是选中");

    harness.click(12.0, name_middle(&harness, 1));
    harness.settle();
    assert!(harness.runtime.app().editing.is_none(), "可能还有第二下");
    wait(&mut harness);
    let editing = harness.runtime.app().editing.as_ref();
    assert_eq!(editing.map(|(index, _)| *index), Some(1));

    // 点在名字右边的空处不算。
    let mut harness = shown();
    click_and_wait(&mut harness, 1);
    harness.click(400.0, row_middle(1));
    wait(&mut harness);
    assert!(harness.runtime.app().editing.is_none());
}

#[test]
fn doing_anything_else_right_after_the_press_does_not_start_editing() {
    type Interrupt = fn(&mut Harness<Names>);
    let interrupts: [(&str, Interrupt); 4] = [
        ("双击", |harness| {
            harness.click(12.0, name_middle(harness, 1));
        }),
        ("按键", |harness| {
            harness.send(InputEvent::Key(KeyInput {
                key: Key::Down,
                text: None,
                modifiers: Modifiers::default(),
            }));
        }),
        ("滚动", |harness| harness.wheel(12.0, 60.0, 1.0)),
        ("别处换了选中", |harness| {
            harness.change(|app| app.selection = Selection::only(3));
        }),
    ];
    for (what, interrupt) in interrupts {
        let mut harness = shown();
        click_and_wait(&mut harness, 1);
        harness.click(12.0, name_middle(&harness, 1));
        interrupt(&mut harness);
        wait(&mut harness);
        assert!(harness.runtime.app().editing.is_none(), "{what}");
    }

    // 按住拖走。
    let mut harness = shown();
    click_and_wait(&mut harness, 1);
    let y = name_middle(&harness, 1);
    harness.point_at(None, 12.0, y);
    harness.send(InputEvent::PointerPressed {
        x: 12.0,
        y,
        button: PointerButton::Primary,
    });
    harness.point_at(None, 60.0, y + 30.0);
    harness.send(InputEvent::PointerReleased {
        x: 60.0,
        y: y + 30.0,
        button: PointerButton::Primary,
    });
    wait(&mut harness);
    assert!(harness.runtime.app().editing.is_none(), "拖走");
}

#[test]
fn the_box_lies_over_the_name_and_grows_with_it_up_to_its_limit() {
    let mut harness = shown();
    harness.change(|app| app.editing = Some((2, app.names[2].clone())));
    harness.settle();
    let short = editor(&harness).expect("框浮出来了");
    let row = ROW as i32 * 2;
    assert!(short.y <= row && short.bottom() > row, "{short:?}");
    assert!(short.width < MOST as i32);

    type_text(&mut harness, " with quite a few more words after it");
    let wide = editor(&harness).expect("还在");
    assert!(wide.width > short.width);
    assert_eq!(wide.height, short.height, "一行放得下不折");

    type_text(
        &mut harness,
        " and then so many of them that one line cannot hold it",
    );
    let folded = editor(&harness).expect("还在");
    assert!(folded.width <= MOST as i32);
    assert!(folded.height > short.height, "到了最宽就折行");
    assert!(folded.height > ROW as i32, "比一行高也不被那一行裁掉");

    // 粘进来一大段：高到几行为止，光标还看得见。
    harness.send(InputEvent::Pasted(Transfer::Text(
        "很长的一行\n".repeat(200),
    )));
    harness.settle();
    let tall = editor(&harness).expect("还在");
    assert!(tall.bottom() <= HEIGHT as i32 && tall.y >= 0, "{tall:?}");
    let caret = harness.runtime.text_cursor(crate::MAIN_WINDOW).unwrap();
    assert!(tall.contains_rect(caret), "{caret:?} 在 {tall:?} 里");
    let draft = harness.runtime.app().editing.as_ref().unwrap().1.clone();
    assert!(!draft.contains('\n'), "名字是一行");

    harness.send(InputEvent::Key(KeyInput {
        key: Key::Enter,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    assert_eq!(harness.runtime.app().names[2], draft, "回车是交");
    assert!(editor(&harness).is_none(), "淡掉以后拿走");
}

#[test]
fn a_centered_box_grows_both_ways_and_stays_inside_the_list() {
    let mut names = Names::new();
    names.as_grid = true;
    let mut harness = Harness::new(names, WIDTH, HEIGHT);
    harness.settle();
    let long = "a name long enough to be wider than its own cell.txt";
    // 第 2 列在中间，第 0 列贴着左边；第 25 个在最后看得见的一行。
    for index in [2, 0, 25] {
        harness.change(|app| app.editing = Some((index, long.to_owned())));
        harness.settle();
        let shown = editor(&harness).expect("框浮出来了");
        assert!(shown.x >= 0 && shown.right() <= WIDTH as i32, "{shown:?}");
        assert!(shown.y >= 0 && shown.bottom() <= HEIGHT as i32, "{shown:?}");
        if index == 2 {
            let cell = f64::from(WIDTH) / 5.0;
            let middle = f64::from(shown.x) + f64::from(shown.width) / 2.0;
            assert!((middle - 2.5 * cell).abs() < 8.0, "{shown:?}");
        }
    }
}

/// 改成的名字用不了：框下面多出一行写为什么，框不变宽。
#[test]
fn a_problem_unfolds_below_the_box_without_widening_it() {
    let mut harness = shown();
    harness.change(|app| app.editing = Some((1, "taken.txt".into())));
    harness.settle();
    let before = editor(&harness).unwrap();
    harness.change(|app| {
        app.problem = Some("A file or folder with this name already exists.".into());
    });
    harness.frame();
    let halfway = editor(&harness).unwrap();
    harness.settle();
    let after = editor(&harness).unwrap();
    assert_eq!(after.width, before.width);
    assert!(after.height > before.height + 10, "{before:?} {after:?}");
    assert!(halfway.height < after.height, "撑开，不是一下冒出来");
}
