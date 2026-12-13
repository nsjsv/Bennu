//! 一行字：分段排的各段按自己的颜色画在自己的位置上；只有一段的和普通的一行一模一样。

use crate::{Canvas, Color, FontWeight, Rect, TextSystem};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 40;

/// `x` 从 `from` 到 `to` 这几列里，有没有偏红、偏蓝的像素（预乘 RGBA）。
fn tints(canvas: &Canvas, from: i32, to: i32) -> (bool, bool) {
    let (mut red, mut blue) = (false, false);
    for y in 0..HEIGHT as usize {
        for x in from.max(0) as usize..(to as usize).min(WIDTH as usize) {
            let at = (y * WIDTH as usize + x) * 4;
            let pixel = &canvas.pixels()[at..at + 4];
            red |= pixel[0] > 60 && pixel[2] < 20;
            blue |= pixel[2] > 60 && pixel[0] < 20;
        }
    }
    (red, blue)
}

/// `x` 从 `from` 到 `to` 这几列里通道 `channel` 加起来有多少：同样的字，笔画越粗越多。
fn ink(canvas: &Canvas, from: i32, to: i32, channel: usize) -> u32 {
    let mut sum = 0;
    for y in 0..HEIGHT as usize {
        for x in from.max(0) as usize..(to as usize).min(WIDTH as usize) {
            sum += u32::from(canvas.pixels()[(y * WIDTH as usize + x) * 4 + channel]);
        }
    }
    sum
}

#[test]
fn each_span_is_painted_in_its_own_color_where_it_sits() {
    let mut text = TextSystem::new();
    let line = text.rich_line(
        &[("MMMM", FontWeight::Regular), ("MMMM", FontWeight::Bold)],
        24.0,
    );
    let mut canvas = Canvas::new(WIDTH, HEIGHT);
    let colors = [Color::hex(0xff0000), Color::hex(0x0000ff)];
    line.draw_spans(
        &mut canvas.painter(Rect::new(0, 0, WIDTH as i32, HEIGHT as i32)),
        &mut text,
        (0, 0),
        WIDTH as i32,
        &colors,
    );
    let split = line.x_at(4).round() as i32;
    assert_eq!(tints(&canvas, 0, split - 1), (true, false), "前一段红");
    assert_eq!(
        tints(&canvas, split + 1, WIDTH as i32),
        (false, true),
        "后一段蓝"
    );
    // 粗体不一定更宽（有的字体粗细两款字宽一样），笔画一定更粗。
    let (regular, bold) = (
        ink(&canvas, 0, split, 0),
        ink(&canvas, split, WIDTH as i32, 2),
    );
    assert!(
        bold > regular * 11 / 10,
        "后一段是粗的：{bold} 对 {regular}"
    );
}

#[test]
fn a_single_span_draws_exactly_like_a_plain_line() {
    let mut text = TextSystem::new();
    let content = "季度报告 report_2026.pdf";
    let plain = text.line(content, 20.0, FontWeight::Medium);
    let rich = text.rich_line(&[(content, FontWeight::Medium)], 20.0);
    assert_eq!(plain.width(), rich.width());
    let color = Color::hex(0x336699);
    // 放得下和要截断的都一样。
    for max_width in [WIDTH as i32, 120] {
        let mut canvases = [Canvas::new(WIDTH, HEIGHT), Canvas::new(WIDTH, HEIGHT)];
        let clip = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
        plain.draw_fitted(
            &mut canvases[0].painter(clip),
            &mut text,
            4,
            2,
            max_width,
            color,
        );
        rich.draw_spans(
            &mut canvases[1].painter(clip),
            &mut text,
            (4, 2),
            max_width,
            &[color],
        );
        assert!(
            canvases[0].pixels() == canvases[1].pixels(),
            "{max_width} 宽"
        );
    }
}
