//! 查表、按向量排的那条路和逐像素的公式算出来一样；色度补得平滑；渐变抖动以后平均还是原来的值。

use super::*;
use crate::image::Image;

const PQ: f32 = 1.0;
const HLG: f32 = 2.0;
const PLAIN: f32 = 0.0;

/// 有限范围的 BT.709 矩阵；`transfer`、要不要从 BT.2020 换原色。
fn params(depth: SampleDepth, transfer: f32, wide: f32) -> ColorParams {
    ColorParams {
        rows: [
            [1.0, 0.0, 1.5748, 0.0],
            [1.0, -0.187_324, -0.468_124, 0.0],
            [1.0, 1.8556, 0.0, 0.0],
        ],
        modes: [depth.code_divisor(), transfer, wide, 1000.0],
    }
}

/// `width × height` 的一帧，每个亮度、色度采样照给的算（10 位的码值，8 位的再砍两位）。
fn frame(
    (width, height): (u32, u32),
    color: ColorParams,
    luma: impl Fn(u32, u32) -> u16,
    chroma: impl Fn(u32, u32) -> [u16; 2],
) -> VideoFrame {
    let depth = match color.modes[0] > 1.0 {
        true => SampleDepth::Sixteen,
        false => SampleDepth::Eight,
    };
    let mut bytes = Vec::new();
    let mut push = |code: u16| match depth {
        SampleDepth::Eight => bytes.push((code >> 2) as u8),
        SampleDepth::Sixteen => bytes.extend((code << 6).to_le_bytes()),
    };
    for y in 0..height {
        for x in 0..width {
            push(luma(x, y));
        }
    }
    for y in 0..height / 2 {
        for x in 0..width / 2 {
            chroma(x, y).into_iter().for_each(&mut push);
        }
    }
    VideoFrame::new(width, height, depth, color, bytes).expect("偶数边、字节数对")
}

fn on_screen(frame: &VideoFrame, width: u32, height: u32) -> Image {
    frame.scaled(width, height)
}

/// 画出来的第 `(x, y)` 个像素的 R、G、B。
fn shown(image: &Image, x: u32, y: u32) -> [u8; 3] {
    let at = (y * image.width() + x) as usize;
    let [b, g, r, _] = image.premultiplied_pixels().as_chunks::<4>().0[at];
    [r, g, b]
}

/// 一片一样的颜色，每种传输、几种亮度和颜色：查表的和公式差不到一档。
#[test]
fn looking_colors_up_gives_what_the_formulas_say() {
    for (depth, transfer, wide) in [
        (SampleDepth::Eight, PLAIN, 0.0),
        (SampleDepth::Eight, PLAIN, 1.0),
        (SampleDepth::Sixteen, PLAIN, 0.0),
        (SampleDepth::Sixteen, PQ, 1.0),
        (SampleDepth::Sixteen, HLG, 1.0),
    ] {
        let color = params(depth, transfer, wide);
        for luma in (64..=940).step_by(73) {
            for chroma in [[512, 512], [440, 600], [620, 460]] {
                let image = on_screen(&frame((16, 16), color, |_, _| luma, |_, _| chroma), 8, 8);
                let stored = |code: u16| match depth {
                    SampleDepth::Eight => f32::from(code >> 2),
                    SampleDepth::Sixteen => f32::from(code << 6),
                };
                let exact = color.display_rgb(stored(luma), stored(chroma[0]), stored(chroma[1]));
                for (got, exact) in shown(&image, 3, 5).into_iter().zip(exact) {
                    let away = (f32::from(got) - exact * 255.0).abs();
                    assert!(
                        away <= 1.0,
                        "{color:?} 亮度 {luma} 色度 {chroma:?}：{got}，该是 {}",
                        exact * 255.0
                    );
                }
            }
        }
    }
}

/// 色度一半密：换色的边上补成一段过渡，不是两个像素一块的台阶。
#[test]
fn chroma_is_filled_in_smoothly_between_its_samples() {
    let color = params(SampleDepth::Eight, PLAIN, 0.0);
    // 右边的色度一点点变红。
    let ramp = |x: u32, _: u32| [512, 512 + (x as u16) * 8];
    let image = on_screen(&frame((64, 16), color, |_, _| 500, ramp), 64, 16);
    let red: Vec<i32> = (8..56).map(|x| i32::from(shown(&image, x, 7)[0])).collect();
    let steps: Vec<i32> = red.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(steps.iter().all(|step| (0..=3).contains(step)), "{steps:?}");
    // 一个色度采样变 2 档、R 就变三档多：台阶的话隔一个像素才变一次。
    let flat = steps.windows(2).filter(|pair| pair[0] == 0 && pair[1] == 0);
    assert_eq!(flat.count(), 0, "{steps:?}");
}

/// 10 位里比 8 位还细的一档：抖动以后几个像素的平均还分得出来。
#[test]
fn shades_finer_than_eight_bits_survive_on_average() {
    let color = params(SampleDepth::Sixteen, PLAIN, 0.0);
    let average = |code: u16| {
        let image = on_screen(
            &frame((16, 16), color, |_, _| code, |_, _| [512, 512]),
            16,
            16,
        );
        let sum: u32 = (0..256)
            .map(|at| u32::from(shown(&image, at % 16, at / 16)[1]))
            .sum();
        sum as f32 / 256.0
    };
    let averages: Vec<f32> = (500..508).map(average).collect();
    for pair in averages.windows(2) {
        assert!((pair[1] - pair[0] - 0.291).abs() < 0.06, "{averages:?}");
    }
}

/// 分成几条各自缩的，接缝上和旁边一样：一个斜着的渐变每行都比上一行亮一点。
#[test]
fn bands_meet_without_a_seam() {
    let color = params(SampleDepth::Sixteen, PLAIN, 0.0);
    let video = frame(
        (64, 1080),
        color,
        |_, y| 64 + (y as u16) * 3 / 4,
        |_, _| [512, 512],
    );
    for height in [720, 1080, 1440] {
        let image = on_screen(&video, 48, height);
        let row = |y: u32| -> i32 { (0..8).map(|x| i32::from(shown(&image, x, y)[0])).sum() };
        for y in 8..height - 8 {
            let step = row(y + 1) - row(y);
            assert!(
                (-6..=10).contains(&step),
                "{height} 高的第 {y} 行跳了 {step}"
            );
        }
    }
}

/// 一条里各步花多久（一个线程）：`cargo test --profile fast -p tondo conversion_steps -- --ignored --nocapture`。
#[test]
#[ignore = "量快慢时手动跑"]
fn conversion_steps() {
    for (depth, transfer) in [(SampleDepth::Eight, PLAIN), (SampleDepth::Sixteen, PQ)] {
        for (size, width, height) in [
            ((1920, 1080), 1280, 720),
            ((1920, 1080), 1920, 1080),
            ((1920, 1080), 2560, 1440),
            ((3840, 2160), 2560, 1440),
        ] {
            let color = params(depth, transfer, transfer);
            let video = frame(
                size,
                color,
                |x, y| 64 + ((x * 7 + y * 13) % 800) as u16,
                |x, y| [400 + (x % 200) as u16, 400 + (y % 200) as u16],
            );
            let colors = Colors::of(color);
            let (luma, chroma) = scalings(&video, width, height);
            let mut spent = [std::time::Duration::ZERO; 3];
            let mut shown = vec![0; width * 4];
            for _ in 0..4 {
                for first in (0..height).step_by(BAND_ROWS) {
                    let (mut lumas, mut chromas) = (luma.rows_from(first), chroma.rows_from(first));
                    for row in first..height.min(first + BAND_ROWS) {
                        let started = std::time::Instant::now();
                        let [y] = lumas.next_row();
                        let after_luma = std::time::Instant::now();
                        let [cb, cr] = chromas.next_row();
                        let after_chroma = std::time::Instant::now();
                        colors.paint([y, cb, cr], &DITHER[row % 8], &mut shown);
                        std::hint::black_box(&shown);
                        spent[0] += after_luma - started;
                        spent[1] += after_chroma - after_luma;
                        spent[2] += after_chroma.elapsed();
                    }
                }
            }
            let [y, c, paint] = spent.map(|spent| spent.as_secs_f64() * 250.0);
            println!("{depth:?} {size:?} → {width}×{height}：亮度 {y:.1}，色度 {c:.1}，换颜色 {paint:.1} 毫秒");
        }
    }
}
