//! 一行字：分段排的各段按自己的颜色画在自己的位置上；只有一段的和普通的一行一模一样。

use crate::{Canvas, Color, FontWeight, Rect, TextSystem};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 40;

/// `x` 从 `from` 到 `to` 这几列里，有没有偏红、偏蓝的像素。
fn tints(canvas: &Canvas, from: i32, to: i32) -> (bool, bool) {
    let (mut red, mut blue) = (false, false);
    for y in 0..HEIGHT {
        for x in from.max(0) as u32..(to as u32).min(WIDTH) {
            let [r, _, b, _] = canvas.rgba_at(x, y);
            red |= r > 60 && b < 20;
            blue |= b > 60 && r < 20;
        }
    }
    (red, blue)
}

/// `x` 从 `from` 到 `to` 这几列里通道 `channel`（R、G、B、A 的第几个）加起来有多少：同样的字，笔画
/// 越粗越多。
fn ink(canvas: &Canvas, from: i32, to: i32, channel: usize) -> u32 {
    let mut sum = 0;
    for y in 0..HEIGHT {
        for x in from.max(0) as u32..(to as u32).min(WIDTH) {
            sum += u32::from(canvas.rgba_at(x, y)[channel]);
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

/// 汉字一个个往后排，不会两个叠在一起：排字库的缓存曾把一段字形号（思源黑体里的「背」「胃」）当成附加符号、
/// 宽度清零。系统里没有这款字体时退到别的字体，照样该一个个往后排。
#[test]
fn ideographs_never_lose_their_width() {
    let mut text = TextSystem::new();
    let sample = "窗口透明（背后模糊）胃肯脊";
    let line = text.line(sample, 17.0, FontWeight::Regular);
    let glyphs: Vec<_> = line
        .buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter())
        .collect();
    assert_eq!(glyphs.len(), sample.chars().count());
    for pair in glyphs.windows(2) {
        assert!(
            pair[1].x > pair[0].x,
            "「{}」和「{}」叠在一起",
            &sample[pair[0].start..pair[0].end],
            &sample[pair[1].start..pair[1].end]
        );
    }
}
