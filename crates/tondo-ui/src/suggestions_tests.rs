//! 输入框下面的补全：和框一样宽、贴着框下面，盖住下面的东西；点一条交给应用，框不丢焦点，接着打字。

use tondo::{InputEvent, Key, KeyInput, Modifiers, PointerButton, Rect};

use super::harness::Harness;
use crate::widgets::suggestions::SuggestionList;
use crate::{button, column, suggestions, text_input, App, Element, WindowId, MAIN_WINDOW};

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

fn press(harness: &mut Harness<Address>, (x, y): (f64, f64)) {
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
