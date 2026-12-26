//! 在编辑器里乱按一气：打字、删、选、拖、粘贴、拼字、撤销混着来，帧和帧之间插着几个事件。逐帧核对照样过（见
//! [`super::super::harness`]），解析好的总和原文对得上，最后一路撤销回到打开时的样子。
//!
//! 编辑器一崩，没存的字就没了。

use std::time::{Duration, Instant};

use tondo::{ImeInput, InputEvent, Key, KeyInput, Modifiers, PointerButton, Preedit, Transfer};

use crate::markdown::Document;

use super::{caret, focus, source, writer};

const START: &str = "# Title\n\nSome **bold** text\nand more.\n\n<div align=\"center\">\n  <img src=\"a.png\" width=\"30%\"><br>\n  <h2>In <kbd>HTML</kbd></h2>\n  <table><tr><th>a</th><td>b</td></tr></table>\n</div>\n\n<details><summary>More</summary>\n\nPress <kbd>K</kbd><br>twice.\n\n</details>\n\n- one\n- two\n  - three\n\n> quote\n> more\n\n```rust\nfn main() {}\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n---\n\n中文，和 [link](https://example.org)。\n";

const TYPED: [&str; 26] = [
    "a",
    "word ",
    " ",
    "#",
    "-",
    "*",
    "`",
    ">",
    "|",
    "1",
    ".",
    "[",
    "]",
    "(",
    "~",
    "_",
    "\\",
    "<",
    "</",
    "<br>",
    "中",
    "é",
    "👩‍👩‍👧",
    "e\u{301}",
    "א",
    "\t",
];

const PASTED: [&str; 18] = [
    "\r\n\r\nMore.",
    "- [ ] todo\n- [x] done\n",
    "| x | y |\n|---|---|\n| 中 | **b** |\n",
    "```\ncode\n",
    "```",
    "> > deep\n",
    "[^n]\n\n[^n]: note\n",
    "<b>html</b>\n",
    "\n\n\n",
    "line one\nline two\nline three",
    "    indented\n",
    "![pic](a.png) ~~gone~~ `c`",
    "<p align=\"right\">\n  one <b>two\n</p>\n",
    "\n\n<div align=\"center\">\n\n",
    "\n\n</div>\n\n",
    "<details open><summary>s</summary>",
    "<ul><li>one<li><img src=b.png></ul>",
    "<table>\n<tr><td>x</td><td>y</td></tr>\n",
];

/// 每次一样的随机数。
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn one_of<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[self.below(choices.len())]
    }

    fn key(&mut self) -> InputEvent {
        let key = self.one_of(&[
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::Home,
            Key::End,
            Key::PageUp,
            Key::PageDown,
            Key::Backspace,
            Key::Backspace,
            Key::Delete,
            Key::Enter,
            Key::Tab,
        ]);
        let modifiers = Modifiers {
            shift: self.below(3) == 0,
            ctrl: self.below(4) == 0,
            ..Modifiers::default()
        };
        InputEvent::Key(KeyInput {
            key,
            text: None,
            modifiers,
        })
    }

    fn command(&mut self) -> InputEvent {
        let letter = self.one_of(&["z", "z", "y", "b", "i", "a", "x", "c"]);
        InputEvent::Key(KeyInput {
            key: Key::Other,
            text: Some(letter.into()),
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        })
    }

    fn events(&mut self) -> Vec<InputEvent> {
        let (x, y) = (self.below(420) as f64, self.below(300) as f64);
        let press = |button| InputEvent::PointerPressed { x, y, button };
        let release = |button| InputEvent::PointerReleased { x, y, button };
        let moved = InputEvent::PointerMoved { x, y };
        match self.below(12) {
            0..=3 => vec![InputEvent::Key(KeyInput {
                key: Key::Other,
                text: Some(self.one_of(&TYPED).into()),
                modifiers: Modifiers::default(),
            })],
            4..=6 => vec![self.key()],
            7 => vec![self.command()],
            8 => vec![InputEvent::Pasted(Transfer::Text(
                self.one_of(&PASTED).to_owned(),
            ))],
            9 => vec![
                InputEvent::Ime(ImeInput::Preedit(Some(Preedit {
                    text: "ni'hao".into(),
                    cursor: None,
                }))),
                match self.below(3) {
                    0 => InputEvent::Ime(ImeInput::Preedit(None)),
                    1 => InputEvent::Ime(ImeInput::Commit("你好".into())),
                    _ => self.key(),
                },
            ],
            // 按下和松开之间可能隔着别的：拖着的时候照样打字。
            10 => vec![moved, press(PointerButton::Primary)],
            _ => vec![moved, release(PointerButton::Primary)],
        }
    }
}

/// 平时走一遍，`EDITOR_SECONDS=60` 连着走这么久，`EDITOR_SEED` 从第几遍起。
#[test]
fn whatever_is_pressed_the_editor_goes_on_and_undoes_it_all() {
    let lasting = std::env::var("EDITOR_SECONDS")
        .ok()
        .map(|seconds| Duration::from_secs(seconds.parse().expect("几秒")));
    let first: u64 = match std::env::var("EDITOR_SEED") {
        Ok(seed) => seed.parse().expect("第几遍"),
        Err(_) => 1,
    };
    let started = Instant::now();
    let mut done = 0_u64;
    while lasting.map_or(done < 1, |lasting| started.elapsed() < lasting) {
        walk(first + done);
        done += 1;
    }
    println!("走了 {done} 遍");
}

fn walk(seed: u64) {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut harness = writer(START);
    focus(&mut harness);
    // 崩了时看得到是哪一遍、做了什么。
    println!("EDITOR_SEED={seed}");
    for _ in 0..80 {
        for event in dice.events() {
            println!("{event:?}");
            harness.send(event);
        }
        match dice.below(3) {
            0 => {}
            1 => {
                harness.frame();
            }
            _ => harness.settle(),
        }
        let text = source(&harness);
        assert!(text.is_char_boundary(caret(&harness)), "光标落在字中间");
        assert_eq!(
            harness.runtime.app().draft.state().document,
            Document::parse(&text),
            "{text}"
        );
    }
    harness.send(InputEvent::Ime(ImeInput::Preedit(None)));
    harness.send(InputEvent::PointerReleased {
        x: 0.0,
        y: 0.0,
        button: PointerButton::Primary,
    });
    harness.settle();
    // 滚下去了，开头不在窗口里：滚回来才点得到。
    harness.wheel(200.0, 20.0, -1000.0);
    harness.settle();
    focus(&mut harness);
    for _ in 0..100 {
        super::ctrl(&mut harness, "z");
    }
    assert_eq!(source(&harness), START, "一路撤销回到打开时的样子");
}
