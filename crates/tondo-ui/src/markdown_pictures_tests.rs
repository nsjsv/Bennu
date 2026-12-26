//! 文章里的图：露出来才要、要的时候说最多多宽；到了淡入，下面的让开，看着的上面到了不推；网上的点了才去拿；显示不了的
//! 说为什么；滚远了放掉，回来不跳。编辑器里光标碰到图时原文露出来、图还在。逐帧核对（见 [`super::harness`]）照样过。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use tondo::{Application, Image, InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::markdown::{
    markdown_editor, Document, Draft, MarkdownEditor, MarkdownView, PictureAnswer, PictureWanted,
    Pictures,
};
use crate::{container, markdown, scroll, App, Element, Tone, WindowId, MAIN_WINDOW};

const RED: [u8; 4] = [255, 0, 0, 255];

enum Page {
    Read(Arc<Document>),
    Written(Draft),
}

struct Article {
    page: Page,
    pictures: Pictures,
    wanted: Rc<RefCell<Vec<PictureWanted>>>,
}

impl App for Article {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let page: Element<Self> = match &self.page {
            Page::Read(document) => markdown(Arc::clone(document))
                .pictures(&self.pictures)
                .into(),
            Page::Written(draft) => markdown_editor(draft).pictures(&self.pictures).into(),
        };
        container(scroll(page)).background(Tone::Card).into()
    }
}

fn article(page: Page) -> Harness<Article> {
    let wanted: Rc<RefCell<Vec<PictureWanted>>> = Rc::default();
    let asked = Rc::clone(&wanted);
    let mut harness = Harness::new(
        Article {
            page,
            pictures: Pictures::new(move |want| asked.borrow_mut().push(want)),
            wanted,
        },
        400,
        300,
    );
    harness.settle();
    harness
}

fn reading(source: &str) -> Harness<Article> {
    article(Page::Read(Arc::new(Document::parse(source))))
}

fn red(width: u32, height: u32) -> PictureAnswer {
    let pixels = RED.repeat((width * height) as usize);
    PictureAnswer::Here {
        image: Image::from_rgba(width, height, pixels).unwrap(),
        natural: (width as f32, height as f32),
    }
}

/// 应用在后台解好了，交回来，界面重新描述。
fn put(harness: &mut Harness<Article>, link: &str, answer: PictureAnswer) {
    let wanted = PictureWanted {
        link: link.into(),
        room: 1000,
        shown: None,
        scale: 1.0,
    };
    harness.change(|app| app.pictures.put(&wanted, answer));
}

/// 刚才要了哪些。
fn asked(harness: &Harness<Article>) -> Vec<(String, u32, Option<u32>)> {
    let wanted = harness.runtime.app().wanted.take();
    let plain = |want: PictureWanted| (want.link.to_string(), want.room, want.shown);
    wanted.into_iter().map(plain).collect()
}

fn article_height(harness: &Harness<Article>) -> i32 {
    let bounds = match harness.runtime.app().page {
        Page::Read(_) => harness
            .runtime
            .bounds_of::<MarkdownView<Article>>(MAIN_WINDOW),
        Page::Written(_) => harness
            .runtime
            .bounds_of::<MarkdownEditor<Article>>(MAIN_WINDOW),
    };
    bounds[0].height
}

/// 从上往下头一行、末一行红的。
fn red_rows(harness: &Harness<Article>, x: i32) -> Option<(i32, i32)> {
    let mut rows = (0..300).filter(|y| {
        let [red, green, _, _] = harness.pixel(x, *y);
        red > 250 && green < 5
    });
    let first = rows.next()?;
    Some((first, rows.last().unwrap_or(first)))
}

#[test]
fn a_picture_is_asked_for_in_sight_and_fades_in_at_its_size() {
    let far = "\n\nwords".repeat(60);
    let mut harness = reading(&format!("![alt](a.png)\n\nbelow{far}\n\n![](far.png)\n"));
    let room = harness
        .runtime
        .bounds_of::<MarkdownView<Article>>(MAIN_WINDOW)[0]
        .width as u32;
    assert_eq!(asked(&harness), [("a.png".to_owned(), room, None)]);
    let before = article_height(&harness);
    put(&mut harness, "a.png", red(80, 50));
    harness.frames(2);
    let [red_part, green, ..] = harness.pixel(40, 25);
    assert!(
        red_part > green && green > 5,
        "淡入到一半：{red_part} {green}"
    );
    harness.settle();
    let (top, bottom) = red_rows(&harness, 40).unwrap();
    assert_eq!(bottom - top + 1, 50);
    assert!(article_height(&harness) > before + 20);
    assert_eq!(asked(&harness), []);
}

/// 比这一栏宽的整个缩小；文章里说了多宽的照它要、照它画。
#[test]
fn a_picture_wider_than_the_column_is_shrunk_whole() {
    let mut harness = reading("![](wide.png)");
    let (_, room, ..) = asked(&harness)[0];
    put(&mut harness, "wide.png", red(room * 2, 100));
    harness.settle();
    let (top, bottom) = red_rows(&harness, room as i32 / 2).unwrap();
    assert_eq!(bottom - top + 1, 50);
    let [.., blue, _] = harness.pixel(room as i32 - 1, (top + bottom) / 2);
    assert!(blue < 5, "右边画到了头");
}

#[test]
fn pictures_on_the_web_are_fetched_only_when_clicked() {
    let source = "![one](https://x.y/a.png) ![two](https://x.y/b.png)";
    let mut harness = reading(source);
    let link = |name: &str| format!("https://x.y/{name}.png");
    assert_eq!(asked(&harness), [], "没点就不去拿");
    harness.click(20.0, 10.0);
    harness.settle();
    let mut links: Vec<_> = asked(&harness).into_iter().map(|(link, ..)| link).collect();
    links.sort();
    assert_eq!(links, [link("a"), link("b")], "点一张，这一篇的都拿");
    put(&mut harness, &link("a"), red(60, 40));
    harness.settle();
    assert!(red_rows(&harness, 30).is_some());
}

/// 看着的上面有图到了、变高了：外面的滚动区跟着挪，看着的字不动。
#[test]
fn a_picture_arriving_above_does_not_push_what_is_being_read() {
    let words = "\n\nwords".repeat(40);
    let mut harness = reading(&format!("![](a.png)\n\n![](b.png)\n\n# Mark{words}\n"));
    put(&mut harness, "a.png", red(40, 40));
    harness.settle();
    // 滚到头一张图刚好滚过去，第二张（还没到、只占一行）也滚过去一大半。
    harness.wheel(200.0, 100.0, 1.0);
    harness.settle();
    let bounds = |harness: &Harness<Article>| {
        let view = harness
            .runtime
            .bounds_of::<MarkdownView<Article>>(MAIN_WINDOW)[0];
        (view.y, view.height)
    };
    let (top, height) = bounds(&harness);
    assert!(top < -45, "没滚过去：{top}");
    let row = |harness: &Harness<Article>| -> Vec<[u8; 4]> {
        (0..200).map(|x| harness.pixel(x, 150)).collect()
    };
    let seen = row(&harness);
    put(&mut harness, "b.png", red(40, 90));
    for _ in 0..30 {
        harness.frame();
        assert!(row(&harness) == seen, "看着的字动了");
    }
    let (new_top, new_height) = bounds(&harness);
    assert_eq!(top - new_top, new_height - height);
}

#[test]
fn a_picture_that_cannot_be_shown_says_so_in_place() {
    let mut harness = reading("![logo](gone.png) after");
    put(
        &mut harness,
        "gone.png",
        PictureAnswer::Missing("not found".into()),
    );
    harness.settle();
    let one_line = article_height(&harness);
    assert!(one_line < 40, "只占一行：{one_line}");
    asked(&harness);
    harness.click(20.0, 10.0);
    harness.settle();
    assert_eq!(asked(&harness), [], "不在网上的点了也不去拿");
}

/// 滚远了图放掉（像素没人留着），滚回来先空着一样大的地方再要一次：高不变。
#[test]
fn a_picture_far_out_of_sight_is_let_go_and_comes_back_in_place() {
    let words = "\n\nwords".repeat(900);
    let mut harness = reading(&format!("![](a.png){words}\n"));
    asked(&harness);
    let image = Image::from_rgba(60, 200, RED.repeat(12_000)).unwrap();
    let watch = image.watch();
    let natural = (60.0, 200.0);
    put(
        &mut harness,
        "a.png",
        PictureAnswer::Here { image, natural },
    );
    harness.settle();
    for _ in 0..90 {
        harness.wheel(200.0, 100.0, 5.0);
        harness.settle();
    }
    assert!(!watch.is_alive(), "滚远了还留着像素");
    let height = article_height(&harness);
    harness.wheel(200.0, 100.0, -600.0);
    harness.settle();
    assert_eq!(asked(&harness).len(), 1, "再要一次");
    assert_eq!(article_height(&harness), height);
    put(&mut harness, "a.png", red(60, 200));
    harness.settle();
    assert_eq!(article_height(&harness), height);
    assert_eq!(
        red_rows(&harness, 30).map(|(top, bottom)| bottom - top),
        Some(199)
    );
}

fn key(harness: &mut Harness<Article>, key: Key, text: Option<&str>) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: text.map(Into::into),
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

/// 编辑器：光标挪到图旁边，`![..](..)` 露出来、图还在；挪开收回去；图前图后都能打字。
#[test]
fn the_caret_beside_a_picture_shows_its_source_and_keeps_the_picture() {
    let draft = Draft::new("top\n\nab ![x](a.png) cd\n");
    let mut harness = article(Page::Written(draft.clone()));
    put(&mut harness, "a.png", red(40, 30));
    harness.settle();
    let shown = |harness: &mut Harness<Article>| -> String {
        let nodes = harness.runtime.accessibility_tree(MAIN_WINDOW).nodes;
        let labels: Vec<_> = (nodes.iter())
            .filter_map(|(_, node)| node.label())
            .collect();
        labels
            .iter()
            .find(|label| label.contains("cd"))
            .unwrap()
            .to_string()
    };
    harness.click(5.0, 10.0);
    harness.settle();
    assert_eq!(shown(&mut harness), "ab \u{fffc} cd");
    key(&mut harness, Key::Down, None);
    for _ in 0..2 {
        key(&mut harness, Key::Home, None);
    }
    for _ in 0..3 {
        key(&mut harness, Key::Right, None);
    }
    assert_eq!(shown(&mut harness), "ab \u{fffc}![x](a.png) cd");
    assert!((0..120).any(|x| red_rows(&harness, x).is_some()), "图还在");
    key(&mut harness, Key::Other, Some("!"));
    assert_eq!(draft.text(), "top\n\nab !![x](a.png) cd\n");
    key(&mut harness, Key::End, None);
    assert_eq!(shown(&mut harness), "ab !\u{fffc} cd");
    key(&mut harness, Key::Other, Some("e"));
    assert_eq!(draft.text(), "top\n\nab !![x](a.png) cde\n");
}

/// 同一篇重新读过：图一直在。本机的再看一遍，换过的不闪一下就换上；网上的不再下载，点过的还算点过。
#[test]
fn an_article_read_again_keeps_its_pictures_and_looks_at_local_ones_again() {
    let source = "![](a.png)\n\n![](https://x.y/b.png)\n\n![](https://x.y/c.png)";
    let mut harness = reading(source);
    harness.settle();
    put(&mut harness, "a.png", red(40, 30));
    harness.settle();
    harness.click(20.0, red_rows(&harness, 20).unwrap().1 as f64 + 25.0);
    harness.settle();
    put(&mut harness, "https://x.y/b.png", red(40, 30));
    harness.settle();
    asked(&harness);
    let wanted = Rc::clone(&harness.runtime.app().wanted);
    harness.change(|app| {
        app.page = Page::Read(Arc::new(Document::parse(source)));
        app.pictures = (app.pictures).carried_on(move |want| wanted.borrow_mut().push(want));
    });
    harness.frame();
    let [red_part, green, ..] = harness.pixel(20, 15);
    assert!(red_part > 250 && green < 5, "图没了：{red_part} {green}");
    let mut links: Vec<_> = asked(&harness).into_iter().map(|(link, ..)| link).collect();
    links.sort();
    assert_eq!(links, ["a.png", "https://x.y/c.png"]);
}
