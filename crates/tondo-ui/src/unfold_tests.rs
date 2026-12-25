//! 竖着展开、收起的一块（[`crate::unfold`]）：展开时下面的往下让、内容从上面那一行底下滑出来；收起时照原样缩回去，
//! 期间点不到、Tab 不到，收好了从树里拿掉。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{
    button, column, menu_button, menu_item, text, text_input, unfold, App, Button, Element, Text,
    Unfold, WindowId, MAIN_WINDOW,
};

/// 一行「编辑」，点开下面多一个输入框和「添加」，再下面一行字。
#[derive(Default)]
struct Editor {
    open: bool,
    draft: String,
    added: u32,
    focused: bool,
}

impl App for Editor {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let editor = self.open.then(|| {
            column![
                text_input(self.draft.as_str())
                    .on_focus(|app: &mut Editor, focused| app.focused = focused)
                    .on_change(|app: &mut Editor, text| app.draft = text),
                button("添加").on_press(|app: &mut Editor| app.added += 1),
            ]
            .gap(6.0)
            .into()
        });
        column![text("编辑"), unfold(editor).gap(10.0), text("下面"),]
            .padding(12)
            .into()
    }
}

fn editor(open: bool) -> Harness<Editor> {
    let app = Editor {
        open,
        ..Editor::default()
    };
    let mut harness = Harness::new(app, 300, 240);
    harness.settle();
    harness
}

/// 「下面」那行字的顶。
fn below(harness: &Harness<Editor>) -> i32 {
    harness.runtime.bounds_of::<Text>(MAIN_WINDOW)[1].y
}

/// 「添加」按钮在哪，展开的内容整块多浓。
fn add_button(harness: &Harness<Editor>) -> Option<(tondo::Rect, f32)> {
    let button = harness
        .runtime
        .bounds_of::<Button<Editor>>(MAIN_WINDOW)
        .into_iter()
        .next()?;
    let tree = harness.tree();
    let unfold = tree.collect(|widget| widget.as_any().is::<Unfold<Editor>>())[0];
    Some((button, tree.opacity(tree.children(unfold)[0])))
}

fn tab(harness: &mut Harness<Editor>) {
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Tab,
        text: None,
        modifiers: Modifiers::default(),
    }));
}

#[test]
fn unfolding_pushes_what_is_below_down_and_slides_the_content_out_from_under_the_row_above() {
    let mut harness = editor(false);
    let closed = below(&harness);
    assert!(add_button(&harness).is_none(), "收着：不在树里");
    harness.change(|app| app.open = true);
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        // 改了以后那一帧排版时才知道，下一帧起动。
        if let (Some((button, shown)), true) = (add_button(&harness), below(&harness) > closed) {
            frames.push((below(&harness), button.y, shown));
        }
    }
    let (button, shown) = add_button(&harness).expect("展开了");
    let open = below(&harness);
    assert_eq!(shown, 1.0);
    assert!(
        open > closed + button.height,
        "下面的让开了内容加间距那么多"
    );
    let rising: Vec<i32> = frames.iter().map(|frame| frame.0).collect();
    assert!(
        rising.windows(2).all(|pair| pair[0] <= pair[1]),
        "一路往下让，不冲过头再回来：{rising:?}"
    );
    let (first_below, first_y, first_shown) = frames[0];
    assert!(
        first_below > closed && first_below < open,
        "一点点让开：{frames:?}"
    );
    assert!(first_y < button.y, "内容从上面滑下来：{frames:?}");
    assert!(first_shown > 0.0 && first_shown < 1.0, "淡入着：{frames:?}");
}

#[test]
fn folding_keeps_the_content_as_it_was_but_out_of_reach_until_it_is_gone() {
    // 打开时就展开着：直接是展开的样子，不从零长出来。
    let mut harness = Harness::new(
        Editor {
            open: true,
            ..Editor::default()
        },
        300,
        240,
    );
    harness.frame();
    let (button, shown) = add_button(&harness).expect("开着");
    assert_eq!(shown, 1.0);
    harness.settle();
    let open = below(&harness);
    harness.change(|app| app.open = false);
    harness.frames(2);
    let (leaving, _) = add_button(&harness).expect("还在收");
    assert!(below(&harness) < open, "下面的往回收");
    assert!(leaving.y < button.y, "内容往上缩回去");
    // 收着的这会儿点它、Tab 都落不进去：里面的回调是收起前的。
    harness.click(
        f64::from(leaving.x) + 6.0,
        f64::from(leaving.y + leaving.height) - 3.0,
    );
    assert_eq!(harness.runtime.app().added, 0, "点不到收着的按钮");
    tab(&mut harness);
    assert!(!harness.runtime.app().focused, "Tab 不进收着的输入框");
    harness.settle();
    assert!(add_button(&harness).is_none(), "收好了从树里拿掉");
    assert!(below(&harness) < open);
}

#[test]
fn folding_while_typing_inside_takes_the_focus_away() {
    let mut harness = editor(true);
    tab(&mut harness);
    harness.settle();
    assert!(harness.runtime.app().focused);
    harness.change(|app| app.open = false);
    harness.frames(2);
    assert!(
        !harness.runtime.app().focused,
        "收起的框交出焦点、收到失去焦点"
    );
    harness.settle();
}

#[test]
fn unfolding_again_halfway_turns_back_from_where_it_is() {
    let mut harness = editor(true);
    let open = below(&harness);
    harness.change(|app| app.open = false);
    harness.frames(3);
    let before = below(&harness);
    harness.frame();
    let halfway = below(&harness);
    assert!(halfway < open);
    harness.change(|app| app.open = true);
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        frames.push(below(&harness));
    }
    // 改了以后那一帧照旧收着（下一帧才起动），之后从那里往回走，不先跳到收好或开好。
    let lowest = frames.iter().copied().min().expect("动了几帧");
    let turn = frames.iter().position(|y| *y == lowest).expect("在里面");
    assert!(
        lowest >= halfway - (before - halfway) && turn <= 1,
        "从收到一半的地方往回走：{halfway} → {frames:?}"
    );
    assert!(
        frames[turn..].windows(2).all(|pair| pair[0] <= pair[1]),
        "一路往下让：{frames:?}"
    );
    assert_eq!(below(&harness), open);
    // 回来的还是同一个按钮、能点。
    let (button, _) = add_button(&harness).expect("展开着");
    harness.click(f64::from(button.x) + 6.0, f64::from(button.y) + 6.0);
    assert_eq!(harness.runtime.app().added, 1);
}

#[test]
fn with_reduced_motion_it_unfolds_and_folds_in_one_frame() {
    let mut harness = editor(false);
    harness.runtime.system_settings(tondo::SystemSettings {
        reduced_motion: true,
        ..tondo::SystemSettings::default()
    });
    let closed = below(&harness);
    harness.change(|app| app.open = true);
    harness.frames(2);
    let open = below(&harness);
    assert!(open > closed);
    assert_eq!(add_button(&harness).map(|(_, shown)| shown), Some(1.0));
    assert!(!harness.wants_frame());
    harness.change(|app| app.open = false);
    harness.frames(2);
    assert_eq!(below(&harness), closed);
    assert!(add_button(&harness).is_none());
    tondo::set_reduced_motion(false);
}

/// 上面一条里有个菜单，菜单里有什么现问应用；这一条收起时应用已经没有它要的东西了。
struct Filters {
    choices: Option<Vec<&'static str>>,
}

impl App for Filters {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let bar = self.choices.is_some().then(|| {
            menu_button(text("类型"), |app: &Filters| {
                let choices = app.choices.as_ref().expect("只有画着这一条时才问");
                choices.iter().map(|choice| menu_item(*choice)).collect()
            })
            .into()
        });
        column![unfold(bar)].into()
    }
}

#[test]
fn an_open_menu_closes_with_the_content_it_hangs_on() {
    let filters = Filters {
        choices: Some(vec!["图片", "文档"]),
    };
    let mut harness = Harness::new(filters, 300, 200);
    harness.settle();
    let menus = |harness: &Harness<Filters>| harness.tree().popups().len();
    harness.click(10.0, 8.0);
    harness.frames(2);
    assert_eq!(menus(&harness), 1);

    harness.change(|app| app.choices = None);
    harness.settle();

    assert_eq!(menus(&harness), 0);
}
