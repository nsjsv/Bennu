//! 能删的小块（[`crate::tag`]）和会动的折行（[`crate::wrap`]）：点 × 删、后面的滑过来，加的淡入，× 那一头整个能点、
//! 悬停只亮 × 外面的小圈，键盘删；宽度变了直接到位。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{Application, InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::widgets::tag::{Mark, TagBody};
use crate::{
    column, item, space, tag, text_input, wrap, App, Element, Item, WindowId, MAIN_WINDOW,
};

/// 一堆后缀。
struct Extensions {
    names: Vec<String>,
}

impl App for Extensions {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let tags = self
            .names
            .iter()
            .map(|name| {
                let removed = name.clone();
                Element::from(tag(name.as_str()).on_remove(move |app: &mut Extensions| {
                    app.names.retain(|name| *name != removed);
                }))
                .key(name)
            })
            .collect();
        column![wrap(tags).gap(6.0)].padding(10).into()
    }
}

fn extensions(names: &[&str], width: u32) -> Harness<Extensions> {
    let app = Extensions {
        names: names.iter().map(|name| (*name).to_owned()).collect(),
    };
    let mut harness = Harness::new(app, width, 120);
    harness.settle();
    harness
}

/// 各块的范围（物理像素），按树里的顺序。
fn tags(harness: &Harness<Extensions>) -> Vec<tondo::Rect> {
    harness.runtime.bounds_of::<TagBody>(MAIN_WINDOW)
}

/// 各块后面 × 那一头的范围。
fn marks(harness: &Harness<Extensions>) -> Vec<tondo::Rect> {
    harness.runtime.bounds_of::<Mark<Extensions>>(MAIN_WINDOW)
}

fn names(harness: &Harness<Extensions>) -> Vec<String> {
    harness.runtime.app().names.clone()
}

fn key(harness: &mut Harness<Extensions>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

/// 比一行还长的名字截断：整块不出框，× 还点得到。
#[test]
fn a_name_longer_than_the_line_keeps_its_mark_inside() {
    let long = "很长很长".repeat(20);
    let mut harness = extensions(&[&long, "md"], 200);
    let (block, mark) = (tags(&harness)[0], marks(&harness)[0]);
    assert!(block.right() <= 190, "{block:?}");
    assert!(mark.right() <= block.right(), "{mark:?}");
    harness.click(
        f64::from(mark.x + mark.width / 2),
        f64::from(mark.y + mark.height / 2),
    );
    assert_eq!(names(&harness), ["md"]);
}

#[test]
fn removing_a_tag_slides_the_ones_after_it_over() {
    let mut harness = extensions(&["txt", "md", "log"], 400);
    let before = tags(&harness);
    let mark = marks(&harness)[0];
    harness.click(
        f64::from(mark.x + mark.width / 2),
        f64::from(mark.y + mark.height / 2),
    );
    assert_eq!(names(&harness), ["md", "log"]);
    let mut frames = Vec::new();
    while harness.wants_frame() {
        harness.frame();
        frames.push(tags(&harness)[0].x);
    }
    let after = tags(&harness);
    assert_eq!(after[0].x, before[0].x, "md 到了 txt 原来的地方");
    assert_eq!(after[1].x, before[0].x + after[0].width + 6);
    assert!(
        frames.iter().any(|x| *x < before[1].x && *x > before[0].x),
        "滑过去，不是一下跳过去：{frames:?}"
    );
    assert!(
        frames.windows(2).all(|pair| pair[1] <= pair[0]),
        "{frames:?}"
    );
}

#[test]
fn a_new_tag_fades_in_where_it_belongs_and_the_others_stay() {
    let mut harness = extensions(&["txt", "md"], 400);
    let before = tags(&harness);
    harness.change(|app| app.names.push("log".into()));
    harness.frames(2);
    let shown = harness.runtime.opacities_of::<TagBody>(MAIN_WINDOW);
    assert_eq!(tags(&harness)[..2], before[..], "原来的不动");
    // 淡的是包着它的那一层（折行直接管的子控件）：看折行的第三个子控件。
    let tree = harness.tree();
    let tag = tree.collect(|widget| widget.as_any().is::<TagBody>())[2];
    let fading = tree.opacity(tag);
    assert!(fading > 0.0 && fading < 1.0, "淡入着：{fading} {shown:?}");
    harness.settle();
    assert_eq!(harness.tree().opacity(tag), 1.0);
}

#[test]
fn the_whole_end_with_the_cross_takes_the_press_and_only_it_lights_up() {
    let mut harness = extensions(&["txt"], 400);
    let (body, mark) = (tags(&harness)[0], marks(&harness)[0]);
    assert!(
        mark.width >= 24 && mark.height == body.height,
        "× 那一头整个高、24 宽：{mark:?}"
    );
    // 指针在字上：哪儿都不亮。
    let before: Vec<[u8; 4]> = (body.x..body.right())
        .map(|x| harness.pixel(x, body.y + 2))
        .collect();
    harness.send(InputEvent::PointerMoved {
        x: f64::from(body.x + 6),
        y: f64::from(body.y + body.height / 2),
    });
    harness.settle();
    let hovered: Vec<[u8; 4]> = (body.x..body.right())
        .map(|x| harness.pixel(x, body.y + 2))
        .collect();
    assert_eq!(before, hovered, "字上悬停不包整块");
    // 指针在 × 那一头的边上（离图标还远）：照样点得到。
    harness.click(f64::from(mark.x + 2), f64::from(mark.y + 2));
    assert!(names(&harness).is_empty());
    harness.settle();
}

#[test]
fn tab_reaches_each_cross_and_delete_removes_that_tag() {
    let mut harness = extensions(&["txt", "md", "log"], 400);
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Delete);
    assert_eq!(names(&harness), ["txt", "log"]);
    key(&mut harness, Key::Tab);
    key(&mut harness, Key::Backspace);
    assert_eq!(names(&harness).len(), 1);
}

#[test]
fn a_narrower_window_reflows_the_tags_at_once() {
    let mut harness = extensions(&["txt", "md", "log", "conf", "ini"], 400);
    let wide = tags(&harness);
    assert!(wide.iter().all(|tag| tag.y == wide[0].y), "一行放得下");
    let size = tondo::Size {
        width: 120,
        height: 120,
    };
    harness.runtime.configure(MAIN_WINDOW, size, 1.0);
    harness.resize(120, 120);
    harness.frame();
    let narrow = tags(&harness);
    assert!(narrow.iter().any(|tag| tag.y > wide[0].y), "折行了");
    assert!(!harness.wants_frame(), "宽度变了直接到位，不飞");
}

/// 正打着字，旁边挑一个颜色：挑上了，接着打的字还进框里。
#[test]
fn an_item_beside_a_field_can_be_pressed_without_taking_its_focus() {
    #[derive(Default)]
    struct Naming {
        name: String,
        picked: bool,
    }
    impl App for Naming {
        fn view(&self, _window: WindowId) -> Element<Self> {
            column![
                text_input(self.name.as_str())
                    .autofocus()
                    .on_change(|app: &mut Naming, name| app.name = name),
                item(space(40, 40))
                    .keep_focus()
                    .on_press(|app: &mut Naming| app.picked = true),
            ]
            .into()
        }
    }
    let mut harness = Harness::new(Naming::default(), 200, 120);
    harness.settle();
    let color = harness.runtime.bounds_of::<Item<Naming>>(MAIN_WINDOW)[0];
    harness.click(f64::from(color.x + 10), f64::from(color.y + 10));
    harness.send(InputEvent::Key(KeyInput {
        key: Key::Other,
        text: Some("a".into()),
        modifiers: Modifiers::default(),
    }));
    let app = harness.runtime.app();
    assert!(app.picked);
    assert_eq!(app.name, "a");
}
