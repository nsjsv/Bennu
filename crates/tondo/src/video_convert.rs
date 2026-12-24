//! 在 CPU 上把一帧 YUV 变成要画的大小的画面（[`super::VideoFrame::scaled`]）：亮度、色度两层各自直接缩到要画的大小
//! （[`scale`]），再逐像素换颜色，最后抖动着落到 8 位。先换颜色再缩的话，一帧 4K 要转八百万个像素，缩完只剩三分之一；
//! 色度也得先补成和亮度一样大。
//!
//! 公式是 [`ColorParams::display_rgb`]。普通视频按它算出来的系数直接乘；要换原色、压高光的按表查（表也是照那几条公式
//! 算的）：逐像素算幂函数一帧要几百毫秒。落到 8 位时加 8×8 的抖动图案：10 位的渐变直接砍掉低位会出一道道色带。

use std::time::Duration;

use super::{
    compressed_nits, hlg_to_scene, pq_to_nits, ColorParams, SampleDepth, VideoFrame, DISPLAY_GAMMA,
    GAMUT, HLG_PEAK_NITS, SDR_WHITE_NITS,
};
use crate::scene::share_bands_by;

#[path = "video_scale.rs"]
mod scale;

use scale::{Plane, Scaling};

/// 一条多少行：相邻两条在接缝上要多取几行，太窄了白费。
const BAND_ROWS: usize = 64;
/// 色度采样横着和偶数列的亮度对齐（H.264、HEVC、AV1 都默认这样），比放在两个亮度正中偏左四分之一个色度采样。
const CHROMA_SITING: f64 = 0.25;
/// 落到 8 位时加的图案（0..1）：每个像素取整的界线不一样，一片里的平均还是原来的值。
const DITHER: [[f32; GROUP]; 8] = dither_pattern();
/// 一张表多少格，两格之间按直线补：PQ 的 10 位正好一档一格。
const STEPS: usize = 1024;
/// 压高光以前一个通道最亮能到多少尼特：PQ 编得出 10000，HLG 是标称的峰值；从 BT.2020 换过来，纯红会再放大到 1.6605 倍。
const PQ_REACH_NITS: f32 = 10_000.0 * GAMUT_REACH;
const HLG_REACH_NITS: f32 = HLG_PEAK_NITS * GAMUT_REACH;
const GAMUT_REACH: f32 = 1.6605;

/// `frame` 缩到 `size`（宽、高，物理像素），画进 `pixels`（正好那么多像素，画布的字节顺序，每个都盖掉）。
pub(super) fn on_screen(
    frame: &VideoFrame,
    colors: &Colors,
    share: Duration,
    (width, height): (u32, u32),
    pixels: &mut [u8],
) {
    if width == 0 || height == 0 {
        return;
    }
    let row = width as usize * 4;
    let (luma, chroma) = scalings(frame, width as usize, height as usize);
    share_bands_by(share, pixels, row * BAND_ROWS, |index, rows| {
        let first = index * BAND_ROWS;
        let mut lumas = luma.rows_from(first);
        let mut chromas = chroma.rows_from(first);
        for (offset, shown) in rows.chunks_exact_mut(row).enumerate() {
            let [y] = lumas.next_row();
            let [cb, cr] = chromas.next_row();
            colors.paint([y, cb, cr], &DITHER[(first + offset) % 8], shown);
        }
    });
}

/// 亮度、色度两层怎么缩到 `width × height`。
fn scalings(frame: &VideoFrame, width: usize, height: usize) -> (Scaling<'_, 1>, Scaling<'_, 2>) {
    let luma = Plane {
        bytes: frame.luma_bytes(),
        depth: frame.depth(),
        width: frame.width() as usize,
        height: frame.height() as usize,
    };
    let chroma = Plane {
        bytes: frame.chroma_bytes(),
        depth: frame.depth(),
        width: frame.width() as usize / 2,
        height: frame.height() as usize / 2,
    };
    (
        Scaling::new(luma, 0.0, width, height),
        Scaling::new(chroma, CHROMA_SITING, width, height),
    )
}

/// 一路视频的颜色怎么换：先乘加成编码值，再按片源要不要换原色、压高光查表。
pub(super) struct Colors {
    /// R、G、B 三行：`[Y 系数, Cb 系数, Cr 系数, 常数]`，直接作用在采样值上，结果 0..1。
    rows: [[f32; 4]; 3],
    light: Option<Light>,
}

/// 编码值不能直接显示的：换成光、换原色、压高光、再编码。
struct Light {
    /// 编码值（0..1）→ 光：PQ 是尼特，HLG 是场景光，普通视频是相对白的。
    decoded: Box<[f32; STEPS]>,
    /// 场景光再按亮度放大（HLG）：按平方根分格。
    scene_gain: Option<Box<[f32; STEPS]>>,
    wide: bool,
    /// 按最亮的那个通道（[`Self::reach`] 是一格也不剩的那一头，按平方根分格）整体乘多少。
    gain: Box<[f32; STEPS]>,
    reach: f32,
    /// 相对白的光的平方根（0..1）→ 按显示伽马编码的 0..255。按平方根分格：暗处编码值变得快，按光分格不够细。
    encoded: Box<[f32; STEPS]>,
}

impl Colors {
    pub(super) fn of(params: ColorParams) -> Self {
        let rows = params.rows.map(|[y, cb, cr, _]| {
            let codes = |scale: f32| 1.0 / (scale * params.modes[0]);
            let offset = -y * 16.0 / 219.0 - (cb + cr) * 128.0 / 224.0;
            [
                y * codes(219.0),
                cb * codes(224.0),
                cr * codes(224.0),
                offset,
            ]
        });
        let wide = params.modes[2] > 0.5;
        let light = match params.modes[1] as u32 {
            1 => Some(Light::pq(wide, params.modes[3])),
            2 => Some(Light::hlg(wide, params.modes[3])),
            _ => wide.then(Light::display_gamma),
        };
        Self { rows, light }
    }

    /// 一行：缩好的亮度、两个色度换成画布的像素。一组一组来，每一步都是对定长数组的一个循环，编译器排成向量。
    fn paint(&self, planes: [&[f32]; 3], dither: &[f32; GROUP], shown: &mut [u8]) {
        let [(y, last_y), (cb, last_cb), (cr, last_cr)] =
            planes.map(|row| row.as_chunks::<GROUP>());
        let (shown, last_shown) = shown.as_chunks_mut::<4>().0.as_chunks_mut::<GROUP>();
        for (((y, cb), cr), shown) in y.iter().zip(cb).zip(cr).zip(shown) {
            *shown = self.group([y, cb, cr], dither);
        }
        let left = last_y.len();
        if left > 0 {
            let [y, cb, cr] = [last_y, last_cb, last_cr].map(|last| {
                let mut group = [0.0; GROUP];
                group[..left].copy_from_slice(last);
                group
            });
            last_shown.copy_from_slice(&self.group([&y, &cb, &cr], dither)[..left]);
        }
    }

    #[inline(always)]
    fn group(&self, [y, cb, cr]: [&[f32; GROUP]; 3], dither: &[f32; GROUP]) -> [[u8; 4]; GROUP] {
        let mut shades = [[0.0; GROUP]; 3];
        for (channel, [of_y, of_cb, of_cr, offset]) in shades.iter_mut().zip(&self.rows) {
            for at in 0..GROUP {
                channel[at] = of_y * y[at] + of_cb * cb[at] + of_cr * cr[at] + offset;
            }
        }
        match &self.light {
            None => {
                for channel in &mut shades {
                    for value in channel {
                        *value *= 255.0;
                    }
                }
            }
            Some(light) => light.shade(&mut shades),
        }
        let mut pixels = [0xff00_0000; GROUP];
        for (channel, shift) in shades.iter().zip([16, 8, 0]) {
            for at in 0..GROUP {
                let inside = larger(smaller(channel[at], 255.0), 0.0);
                // 四舍五入，加的图案减掉半格。
                let level = whole(larger(inside + (dither[at] - 0.5) * DITHER_SPAN, 0.0));
                pixels[at] |= level << shift;
            }
        }
        pixels.map(u32::to_le_bytes)
    }
}

impl Light {
    fn pq(wide: bool, source_peak: f32) -> Self {
        Self {
            decoded: table(pq_to_nits),
            scene_gain: None,
            wide,
            gain: tone_gains(PQ_REACH_NITS, source_peak),
            reach: PQ_REACH_NITS,
            encoded: display_encoded(),
        }
    }

    fn hlg(wide: bool, source_peak: f32) -> Self {
        Self {
            decoded: table(hlg_to_scene),
            scene_gain: Some(table(|root| HLG_PEAK_NITS * (root * root).powf(0.2))),
            wide,
            gain: tone_gains(HLG_REACH_NITS, source_peak),
            reach: HLG_REACH_NITS,
            encoded: display_encoded(),
        }
    }

    /// 少见的 BT.2020 原色的普通视频：只为换原色解开伽马，不压高光。
    fn display_gamma() -> Self {
        Self {
            decoded: table(|encoded| encoded.powf(DISPLAY_GAMMA)),
            scene_gain: None,
            wide: true,
            gain: table(|_| 1.0),
            reach: 1.0,
            encoded: display_encoded(),
        }
    }

    /// 编码值（0..1）→ 显示的 0..255，没取整。一步一步都写成循环：换成 `map` 编译器不肯展开进来，慢一倍。
    #[inline(always)]
    fn shade(&self, channels: &mut [[f32; GROUP]; 3]) {
        for channel in channels.iter_mut() {
            look_up(&self.decoded, channel);
        }
        if let Some(gains) = &self.scene_gain {
            let [r, g, b] = &*channels;
            let mut gain = [0.0; GROUP];
            for at in 0..GROUP {
                gain[at] = (0.2627 * r[at] + 0.6780 * g[at] + 0.0593 * b[at]).sqrt();
            }
            look_up(gains, &mut gain);
            scale(channels, &gain);
        }
        if self.wide {
            let [r, g, b] = *channels;
            for (channel, [from_r, from_g, from_b]) in channels.iter_mut().zip(&GAMUT) {
                for at in 0..GROUP {
                    channel[at] = from_r * r[at] + from_g * g[at] + from_b * b[at];
                }
            }
        }
        let [r, g, b] = &*channels;
        let mut gain = [0.0; GROUP];
        for at in 0..GROUP {
            let peak = larger(larger(larger(r[at], g[at]), b[at]), 0.0);
            gain[at] = (peak / self.reach).sqrt();
        }
        look_up(&self.gain, &mut gain);
        scale(channels, &gain);
        for channel in channels.iter_mut() {
            for value in channel.iter_mut() {
                *value = larger(*value, 0.0).sqrt();
            }
            look_up(&self.encoded, channel);
        }
    }
}

/// 一组几个像素。太小了刚写进去的一个个数马上当一整个向量读，处理器要等它们落定，查表那几步慢一半。
const GROUP: usize = 64;

#[inline(always)]
fn scale(channels: &mut [[f32; GROUP]; 3], gain: &[f32; GROUP]) {
    for channel in channels {
        for at in 0..GROUP {
            channel[at] *= gain[at];
        }
    }
}

/// `f32::max` 要照顾非数，编译出来多两条指令；这里算不出非数。
#[inline(always)]
fn larger(one: f32, other: f32) -> f32 {
    if one > other {
        one
    } else {
        other
    }
}

#[inline(always)]
fn smaller(one: f32, other: f32) -> f32 {
    if one < other {
        one
    } else {
        other
    }
}

/// 最亮的通道是 `reach × (0..1)²` 尼特时整体乘多少，结果是相对普通视频白的。
fn tone_gains(reach: f32, source_peak: f32) -> Box<[f32; STEPS]> {
    table(|root| {
        // 0 尼特除不出来；离黑最近的一格已经在不压的那一段里。
        let nits = (root * root).max(1e-8) * reach;
        compressed_nits(nits, source_peak) / nits / SDR_WHITE_NITS
    })
}

fn display_encoded() -> Box<[f32; STEPS]> {
    table(|root| (root * root).powf(1.0 / DISPLAY_GAMMA) * 255.0)
}

/// 0..1 均分 [`STEPS`] 格，每格算一次 `value`。
fn table(value: impl Fn(f32) -> f32) -> Box<[f32; STEPS]> {
    let steps: Box<[f32]> = (0..STEPS)
        .map(|step| value(step as f32 / (STEPS - 1) as f32))
        .collect();
    steps.try_into().expect("正好这么多格")
}

/// 这些位置（0..1，出去的算两头）换成表里那里的值，两格之间按直线补：只取最近一格的话光差一丁点，换原色时两个大数相减能
/// 差出一成。
#[inline(always)]
fn look_up(table: &[f32; STEPS], values: &mut [f32; GROUP]) {
    let mut below = [0; GROUP];
    let mut part = [0.0; GROUP];
    for at in 0..GROUP {
        let along = larger(smaller(values[at], 1.0), 0.0) * (STEPS - 1) as f32;
        // 向下取整；正好在最后一格上的算前一格到头。
        let step = whole(larger(smaller(along, (STEPS - 2) as f32 + 0.5) - 0.5, 0.0));
        below[at] = step;
        part[at] = along - step as f32;
    }
    for at in 0..GROUP {
        let step = below[at] as usize;
        let (low, high) = (table[step % STEPS], table[(step + 1) % STEPS]);
        values[at] = low + (high - low) * part[at];
    }
}

/// 不是负的、不太大的数四舍五入：加上一个大数以后小数部分被挤掉、整数就在最低几位，比 `as` 转换（要管溢出、非数）快，
/// 编译器也排得成向量。
#[inline(always)]
fn whole(value: f32) -> u32 {
    const ROUNDING: f32 = 12_582_912.0;
    (value + ROUNDING).to_bits() & 0x3f_ffff
}

/// 图案撑满一格会让正好是整数的值也晃一档；留一点余地。
const DITHER_SPAN: f32 = 0.98;

/// 8×8 的有序抖动图案：每个值正好出现一次，挨着的差得远。
const fn dither_pattern() -> [[f32; GROUP]; 8] {
    let mut pattern = [[0.0; GROUP]; 8];
    let mut y = 0;
    while y < 8 {
        let mut x = 0;
        while x < GROUP {
            // 行、列各一位交错着排，低位在前。
            let mixed = (x % 8) ^ y;
            let mut rank = 0;
            let mut bit = 0;
            while bit < 3 {
                rank = rank << 2 | ((mixed >> bit) & 1) << 1 | ((y >> bit) & 1);
                bit += 1;
            }
            pattern[y][x] = (rank as f32 + 0.5) / 64.0;
            x += 1;
        }
        y += 1;
    }
    pattern
}

#[cfg(test)]
#[path = "video_convert_tests.rs"]
mod tests;
