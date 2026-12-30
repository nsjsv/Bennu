//! 别的文字的字体比界面字体高，字会伸出排好的那一行：哪种控件都要把伸出去的画全，切掉的话字母下面的点没了，
//! 成了另一个字母。

use std::sync::Arc;

use tondo::{Canvas, Color, FontWeight, Rect, TextSystem};

use super::harness::Harness;
use crate::markdown::Document;
use crate::{
    column, folded_input, markdown, paragraph, text, text_area, text_input, App, Element, Theme,
    WindowId, MAIN_WINDOW,
};

const WIDTH: u32 = 240;
const HEIGHT: u32 = 120;
/// 下面带点的阿拉伯字母、叠着的藏文、下行的拉丁字母。
const WORDS: [&str; 3] = ["عربي", "བརྒྱུད", "gjpqy"];

#[derive(Clone, Copy, Debug)]
enum Kind {
    Text,
    Paragraph,
    Input,
    FoldedInput,
    Area,
    Markdown,
}

struct Page {
    kind: Kind,
    words: &'static str,
}

impl App for Page {
    fn theme(&self) -> Theme {
        Theme::light()
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let words = self.words;
        let shown: Element<Self> = match self.kind {
            Kind::Text => text(words).into(),
            Kind::Paragraph => paragraph(words).into(),
            Kind::Input => text_input(words).into(),
            Kind::FoldedInput => folded_input(words, 200.0).into(),
            Kind::Area => text_area(words).into(),
            Kind::Markdown => markdown(Arc::new(Document::parse(words))).into(),
        };
        column![shown].padding(30).into()
    }
}

/// 最高、最低的一笔差几行。窗口的四个圆角是透明的，不看边上。
fn tall(canvas: &Canvas) -> u32 {
    let inked = |y: &u32| (20..WIDTH - 20).any(|x| canvas.rgba_at(x, *y)[0] < 170);
    let rows: Vec<u32> = (20..HEIGHT - 20).filter(inked).collect();
    rows.last().expect("有字") - rows[0]
}

#[test]
fn letters_taller_than_the_line_are_drawn_whole_in_every_kind_of_text() {
    let mut system = TextSystem::new();
    let theme = Theme::light();
    let mut cut = Vec::new();
    for words in WORDS {
        let mut free = Canvas::new(WIDTH, HEIGHT);
        let whole = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
        free.painter(whole).fill_rect(whole, Color::hex(0xffffff));
        let line = system.line(words, theme.text.body, FontWeight::Regular);
        let ink = theme.palette.text;
        line.draw(&mut free.painter(whole), &mut system, 30, 40, ink);
        for kind in [
            Kind::Text,
            Kind::Paragraph,
            Kind::Input,
            Kind::FoldedInput,
            Kind::Area,
            Kind::Markdown,
        ] {
            let mut harness = Harness::new(Page { kind, words }, WIDTH, HEIGHT);
            harness.settle();
            let mut shown = Canvas::new(WIDTH, HEIGHT);
            harness.runtime.paint_all(MAIN_WINDOW, &mut shown);
            if tall(&shown) != tall(&free) {
                cut.push((kind, words, tall(&shown), tall(&free)));
            }
        }
    }
    assert!(cut.is_empty(), "切掉了（画出几行、该有几行）：{cut:?}");
}
