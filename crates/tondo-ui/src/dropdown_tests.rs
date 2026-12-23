//! 窗口里贴着控件下面的一块（`Layer::Dropdown`）：输入框下面的补全和框一样宽，盖住下面的东西，点一条交给
//! 应用，框不丢焦点接着打字；按钮下面弹出的小面板里输入框照常打字、Tab 在里面走，在它外面按了交给应用收起。

use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::suggestions::SuggestionList;
use crate::{
    button, column, come_and_go, space, suggestions, text_input, App, Button, Element, WindowId,
    MAIN_WINDOW,
};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

struct Address {
    draft: String,
    rows: Vec<&'static str>,
    picked: Vec<usize>,
    /// 框丢了焦点没有（`on_focus` 说的）。
    focused: bool,
    /// 补全底下那个按钮被按了几下。
    under: u32,
}

impl App for Address {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let field = text_input(self.draft.as_str())
            .focused(true)
            .on_change(|app: &mut Address, draft| app.draft = draft)
            .on_focus(|app: &mut Address, focused| app.focused = focused);
        column![
            suggestions(field, self.rows.iter().copied())
                .chosen(Some(1))
                .on_pick(|app: &mut Address, row| app.picked.push(row)),
            button("底下").on_press(|app: &mut Address| app.under += 1),
        ]
        .padding(10)
        .into()
    }
}

fn list(harness: &Harness<Address>) -> Vec<Rect> {
    harness
        .runtime
        .bounds_of::<SuggestionList<Address>>(MAIN_WINDOW)
}

fn press<A: App>(harness: &mut Harness<A>, (x, y): (f64, f64)) {
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    harness.settle();
}

#[test]
fn suggestions_hang_under_the_field_and_a_click_picks_one_without_taking_the_keyboard() {
    let address = Address {
        draft: "/ho".into(),
        rows: vec!["/home", "/home/me", "/hosts"],
        picked: Vec::new(),
        focused: true,
        under: 0,
    };
    let mut harness = Harness::new(address, WIDTH, HEIGHT);
    harness.settle();
    let field = harness
        .runtime
        .bounds_of::<crate::TextInput<Address>>(MAIN_WINDOW)[0];
    let [dropdown] = list(&harness)[..] else {
        panic!("有建议时挂着一列");
    };
    assert_eq!(
        (dropdown.x, dropdown.width),
        (field.x, field.width),
        "和框一样宽"
    );
    assert_eq!(dropdown.y, field.bottom() + 4, "贴着框下面");
    // 每条 32 高，上下留 4：第三条在 72 到 104。
    press(
        &mut harness,
        (f64::from(field.x + 40), f64::from(dropdown.y + 88)),
    );
    let app = harness.runtime.app();
    assert_eq!(app.picked, [2]);
    assert_eq!(app.under, 0, "盖住的按钮按不到");
    assert!(app.focused, "框没丢焦点");
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("m".into()),
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    assert_eq!(harness.runtime.app().draft, "/hom", "接着打字");
    harness.change(|app| app.rows.clear());
    harness.settle();
    assert!(list(&harness).is_empty(), "没有建议就收起");
}

/// 筛选条上的一个按钮，按下去下面弹出最小、最大两个输入框。
#[derive(Default)]
struct Sizes {
    open: bool,
    min: String,
    max: String,
    /// 弹出的面板底下那个按钮被按了几下。
    under: u32,
}

impl App for Sizes {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let panel = self.open.then(|| {
            column![
                text_input(self.min.as_str())
                    .focused(true)
                    .on_change(|app: &mut Sizes, min| app.min = min),
                text_input(self.max.as_str()).on_change(|app: &mut Sizes, max| app.max = max),
            ]
            .gap(8.0)
            .width(240.0)
            .into()
        });
        column![
            crate::popover(
                button("大小").on_press(|app: &mut Sizes| app.open = !app.open),
                panel
            )
            .on_dismiss(|app: &mut Sizes| app.open = false),
            button("底下").on_press(|app: &mut Sizes| app.under += 1),
        ]
        .padding(10)
        .into()
    }
}

fn typed<A: App>(harness: &mut Harness<A>, key: Key, text: Option<&str>) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(String::from),
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

#[test]
fn a_popover_takes_typing_moves_between_its_fields_and_goes_away_when_pressed_outside() {
    let mut harness = Harness::new(Sizes::default(), WIDTH, HEIGHT);
    harness.settle();
    let anchor = harness
        .runtime
        .bounds_of::<crate::Button<Sizes>>(MAIN_WINDOW)[0];
    let middle = |rect: Rect| (f64::from(rect.x + 10), f64::from(rect.y + rect.height / 2));
    press(&mut harness, middle(anchor));
    assert!(harness.runtime.app().open);
    let fields = harness
        .runtime
        .bounds_of::<crate::TextInput<Sizes>>(MAIN_WINDOW);
    assert!(fields[0].y > anchor.bottom(), "面板在按钮下面：{fields:?}");
    typed(&mut harness, Key::Other, Some("1"));
    typed(&mut harness, Key::Tab, None);
    typed(&mut harness, Key::Other, Some("2"));
    let app = harness.runtime.app();
    assert_eq!(
        (app.min.as_str(), app.max.as_str()),
        ("1", "2"),
        "Tab 在面板里走"
    );
    assert!(app.open);
    // 按在面板左边留的空处，正好盖着底下那个按钮：不收，也按不到它。
    let under = harness
        .runtime
        .bounds_of::<crate::Button<Sizes>>(MAIN_WINDOW)[1];
    let at = (fields[0].x - 6, under.y + 20);
    assert!(under.contains(f64::from(at.0), f64::from(at.1)) && at.1 > fields[0].y - 12);
    press(&mut harness, (f64::from(at.0), f64::from(at.1)));
    assert!(harness.runtime.app().open);
    assert_eq!(harness.runtime.app().under, 0);
    press(
        &mut harness,
        (f64::from(WIDTH) - 20.0, f64::from(HEIGHT) - 20.0),
    );
    assert!(!harness.runtime.app().open, "在外面按了收起");
}

/// 按钮开关它下面的面板（松开时才算按）：开着时再按一下就收起，不会按下时先被收起、松开时又打开。
#[test]
fn pressing_the_anchor_of_an_open_popover_lets_the_anchor_close_it() {
    let mut harness = Harness::new(Sizes::default(), WIDTH, HEIGHT);
    harness.settle();
    let anchor = harness
        .runtime
        .bounds_of::<crate::Button<Sizes>>(MAIN_WINDOW)[0];
    let at = (f64::from(anchor.x + 10), f64::from(anchor.y + anchor.height / 2));
    press(&mut harness, at);
    assert!(harness.runtime.app().open);
    press(&mut harness, at);
    assert!(!harness.runtime.app().open, "再按一下收起");
}

/// 收起时面板还在淡掉：里面的输入框已经不拿按键，淡完就没了。
#[test]
fn a_closing_popover_fades_out_and_no_longer_takes_typing() {
    let mut harness = Harness::new(Sizes::default(), WIDTH, HEIGHT);
    harness.settle();
    let fields = |harness: &Harness<Sizes>| {
        harness
            .runtime
            .bounds_of::<crate::TextInput<Sizes>>(MAIN_WINDOW)
            .len()
    };
    harness.change(|app| app.open = true);
    harness.settle();
    typed(&mut harness, Key::Other, Some("1"));
    assert_eq!(harness.runtime.app().min, "1");
    harness.change(|app| app.open = false);
    harness.frame();
    assert_eq!(fields(&harness), 2, "还在淡掉");
    typed(&mut harness, Key::Other, Some("2"));
    assert_eq!(harness.runtime.app().min, "1");
    assert_eq!(fields(&harness), 0, "淡完拿掉");
}

/// 有任务时才有的圆钮，开着它弹出的列表；做完清掉以后两样一起没了。
struct Tasks {
    any: bool,
}

impl App for Tasks {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let button = self.any.then(|| {
            let list = Element::from(space(200.0, 100.0));
            crate::popover(button("任务"), Some(list)).into()
        });
        column![come_and_go(button)].into()
    }
}

#[test]
fn an_open_panel_fades_away_together_with_what_it_hangs_from() {
    let mut harness = Harness::new(Tasks { any: true }, WIDTH, HEIGHT);
    harness.settle();
    let button = harness.runtime.bounds_of::<Button<Tasks>>(MAIN_WINDOW)[0];
    let on_panel = |harness: &Harness<Tasks>| harness.pixel(button.x + 60, button.bottom() + 60);
    let ground = harness.pixel(WIDTH as i32 - 1, HEIGHT as i32 - 1);
    let mut seen = vec![on_panel(&harness)];
    assert_ne!(seen[0], ground);
    harness.change(|app| app.any = false);
    while harness.wants_frame() {
        harness.frame();
        seen.push(on_panel(&harness));
    }
    assert_eq!(seen.last(), Some(&ground));
    seen.dedup();
    assert!(seen.len() > 4, "一路淡掉，不是停一会儿再没了：{seen:?}");
}
