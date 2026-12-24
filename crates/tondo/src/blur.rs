//! 背后模糊（毛玻璃）：把一块圆角矩形底下已经画好的内容做高斯模糊。
//!
//! 用三次盒式模糊逼近高斯：每次用滑动窗口求和，计算量只和面积有关，模糊半径再大也一样快。
//! 画布里是预乘透明度的像素，直接对预乘值模糊就是对的。

use std::ops::Range;

use crate::corner::RoundedShape;
use crate::raster::scale_channels;
use crate::scene::{share_bands, Command, BAND_PIXELS};
use crate::{Color, Painter, Rect};

/// 三次盒式模糊合起来逼近标准差 σ 的高斯。
const BOX_PASSES: usize = 3;
/// 模糊到这个程度以上，先把底下那块缩小再模糊、模糊完放大回来：至少缩一半，缩到剩下的模糊约
/// `SMALL_SIGMA` 个小像素。糊成这样看不出缩过；整块只读一遍、写一遍，中间几趟只在小图上做。原来一律只缩
/// 一半，滚过毛玻璃顶栏底下时 2560×1440 上模糊一次 5 毫秒，一半花在小图的几趟上。
const DOWNSAMPLE_FROM_SIGMA: f32 = 3.0;
const SMALL_SIGMA: f32 = 2.0;

/// 一次模糊怎么做：把圆角矩形外面 `reach` 一圈以内（裁剪框以内）的像素按 `factor`×`factor` 取平均缩小
/// （出界的块只平均界内的），横着、竖着各做三次盒式模糊（半径 `radii`，出界按边上的算），再按双线性放大
/// 回来、按圆角的覆盖率盖回去。每一步都按 8 位整数取整，别的画法照做就一模一样。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurPlan {
    pub factor: usize,
    pub radii: [usize; BOX_PASSES],
    pub reach: i32,
}

impl BlurPlan {
    pub(crate) fn new(sigma: f32) -> Self {
        let factor = if sigma >= DOWNSAMPLE_FROM_SIGMA {
            ((sigma / SMALL_SIGMA) as usize).max(2)
        } else {
            1
        };
        let radii = box_radii(sigma / factor as f32);
        let reach = radii.iter().sum::<usize>() as i32 * factor as i32;
        Self {
            factor,
            radii,
            reach,
        }
    }
}

/// 一块毛玻璃：底下已经画好的内容按标准差 `sigma` 像素糊开，再往 `tint` 混过去 `strength` 那么多（0 不变，1 就是
/// 它）。连透明度一起混：底下本来就是这个颜色的，半透明也还是一模一样。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frost {
    pub sigma: f32,
    tint: Color,
    strength: f32,
    feather: f32,
    hollow: Rect,
}

/// 盖回画布时怎么盖。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wash {
    /// 混进去的颜色：按浓度预乘过的，字节按画布的顺序 B、G、R、A。
    pub tint: [u8; 4],
    /// 糊开的留多少（0..=255）。
    pub keep: u8,
    /// 离边不到这么远（像素）的渐渐淡出来：正好在边上的一点不盖。
    pub feather: f32,
    /// 这一块里不盖。
    pub hollow: Rect,
}

impl Frost {
    /// 只糊开，不盖颜色。
    pub fn new(sigma: f32) -> Self {
        Self {
            sigma,
            tint: Color::TRANSPARENT,
            strength: 0.0,
            feather: 0.0,
            hollow: Rect::default(),
        }
    }

    pub fn tint(self, tint: Color, strength: f32) -> Self {
        Self {
            tint,
            strength,
            ..self
        }
    }

    /// 从边上往里 `width` 像素渐渐糊开：里面的和外面清楚的连得上，没有一道边。
    pub fn feather(self, width: f32) -> Self {
        Self {
            feather: width,
            ..self
        }
    }

    /// `inner` 里不盖：紧接着要在那里再放一块玻璃（[`Painter::blur_again`]），盖了也看不见。
    pub fn around(self, inner: Rect) -> Self {
        Self {
            hollow: inner,
            ..self
        }
    }

    pub(crate) fn wash(self) -> Wash {
        Wash {
            tint: self.tint.premultiplied(self.strength),
            keep: 255 - (self.strength * 255.0 + 0.5) as u8,
            feather: self.feather,
            hollow: self.hollow,
        }
    }
}

impl Painter<'_> {
    /// 在圆角矩形 `rect`（角半径 `corner`）上盖一块毛玻璃 `frost`，圆角外面不动。要读 `rect` 外面 [`blur_reach`]
    /// 那么宽一圈的像素：调用方要保证那一圈和它在同一次重画里已经画好（见 [`crate::Damage::absorb`]），读到裁剪框
    /// 外的部分按边上的像素延伸。
    pub fn blur_behind(&mut self, rect: Rect, corner: f32, frost: Frost) {
        self.record(
            rect,
            Command::Blur {
                rect,
                corner,
                frost,
            },
        );
    }

    /// 再盖一次这块画布上最近糊的那一份（[`Self::blur_behind`]），不用重新读、重新糊：底下的没变、只是上面的东西变了，
    /// 画哪儿补哪儿；或者在糊好的那块里再放一块，形状、盖的颜色不一样。`rect` 在那次的里面，糊多开也和那次一样。
    pub fn blur_again(&mut self, rect: Rect, corner: f32, frost: Frost) {
        self.record(
            rect,
            Command::BlurAgain {
                rect,
                corner,
                frost,
            },
        );
    }
}

/// 模糊用的缓冲区，跨帧留着：缩小的图来回倒的两块，放大回去时横着放大好的那几行小图。最近糊好的那一份在 `front` 里，
/// `kept` 是它对着画布上哪儿；盖回去时 `back` 里是盖好颜色的。
#[derive(Default)]
pub(crate) struct BlurBuffers {
    front: Vec<u8>,
    back: Vec<u8>,
    wide: Vec<u16>,
    kept: Option<SmallArea>,
}

/// 缩小的图：`width`×`height`，一格是画布上 `factor`×`factor` 那么大，左上角对着画布上的 `origin`。
#[derive(Clone, Copy)]
struct SmallArea {
    width: usize,
    height: usize,
    factor: usize,
    origin: (i32, i32),
}

/// 见 [`Painter::blur_behind`]：在整块画布（`canvas_width` 宽）上、只改 `clip` 里的像素。
pub(crate) fn blur_behind(
    pixels: &mut [u8],
    canvas_width: i32,
    clip: Rect,
    (rect, corner, frost): (Rect, f32, Frost),
    buffers: &mut BlurBuffers,
) {
    let write = rect.intersect(clip);
    if write.is_empty() {
        return;
    }
    let plan = BlurPlan::new(frost.sigma);
    let source = rect.inset(-plan.reach).intersect(clip);
    let factor = plan.factor;
    let (width, height) = (
        (source.width as usize).div_ceil(factor),
        (source.height as usize).div_ceil(factor),
    );
    let columns = canvas_width as usize;
    let BlurBuffers {
        front, back, kept, ..
    } = buffers;
    front.resize(width * height * 4, 0);
    back.resize(width * height * 4, 0);
    downsample(pixels, columns, source, factor, front, width);
    for radius in plan.radii {
        box_pass(front, back, (width, height), radius, Direction::Horizontal);
        std::mem::swap(front, back);
    }
    for radius in plan.radii {
        box_pass(front, back, (width, height), radius, Direction::Vertical);
        std::mem::swap(front, back);
    }
    *kept = Some(SmallArea {
        width,
        height,
        factor,
        origin: (source.x, source.y),
    });
    blur_again(pixels, canvas_width, clip, (rect, corner, frost), buffers);
}

/// 见 [`Painter::blur_again`]：最近糊好的那一份盖回画布上 `clip` 里的那块。
pub(crate) fn blur_again(
    pixels: &mut [u8],
    canvas_width: i32,
    clip: Rect,
    (rect, corner, frost): (Rect, f32, Frost),
    buffers: &mut BlurBuffers,
) {
    let write = rect.intersect(clip);
    if write.is_empty() {
        return;
    }
    let BlurBuffers {
        front,
        back,
        wide,
        kept,
    } = buffers;
    let area = kept.expect("这块画布上糊过");
    // 玻璃的颜色盖在模糊好的小图上：盖颜色和双线性插值都是按通道的线性运算，先盖后放大一样，小图上盖只要几千个点。
    let wash = frost.wash();
    let (tint, keep) = (u32::from_le_bytes(wash.tint), u32::from(wash.keep));
    let washed = back.as_chunks_mut::<4>().0.iter_mut();
    for (washed, soft) in washed.zip(front.as_chunks::<4>().0) {
        *washed = (tint + scale_channels(u32::from_le_bytes(*soft), keep)).to_le_bytes();
    }
    let small = Small { pixels: back, area };
    let cover = Cover {
        shape: RoundedShape::new(rect, corner, 0.0),
        rect,
        feather: wash.feather,
    };
    for strip in write.minus(wash.hollow) {
        upsample(pixels, canvas_width as usize, strip, &cover, &small, wide);
    }
}

/// 盖到哪、每个点盖多少：圆角的覆盖率，离边不到 `feather` 的再淡一些。
struct Cover {
    shape: RoundedShape,
    rect: Rect,
    feather: f32,
}

impl Cover {
    /// 离两头 `start`、`end` 近的那头有多远，合 `feather` 的几成（0–1）。
    fn ramp(&self, at: i32, start: i32, end: i32) -> f32 {
        if self.feather <= 0.0 {
            return 1.0;
        }
        let center = at as f32 + 0.5;
        let inside = (center - start as f32).min(end as f32 - center);
        (inside / self.feather).clamp(0.0, 1.0)
    }

    /// 第 `y` 行里盖多少只看横着离边多远的那一段（圆角里面，上下也离边够远），和其中盖满的那一段。
    fn spans(&self, y: i32) -> (Range<i32>, Range<i32>) {
        let (start, end, interior) = self.shape.row_interior(y);
        if interior * self.ramp(y, self.rect.y, self.rect.bottom()) < 1.0 {
            return (self.rect.x..self.rect.x, self.rect.x..self.rect.x);
        }
        let feather = self.feather.ceil() as i32;
        let solid = start.max(self.rect.x + feather)..end.min(self.rect.right() - feather);
        (start..end, solid)
    }

    fn at(&self, x: i32, y: i32) -> f32 {
        let across = self.ramp(x, self.rect.x, self.rect.right());
        let down = self.ramp(y, self.rect.y, self.rect.bottom());
        self.shape.coverage(x, y) * across.min(down)
    }
}

/// 模糊好的小图。
struct Small<'a> {
    pixels: &'a [u8],
    area: SmallArea,
}

/// 把小图双线性放大回画布上的 `write`，按 `cover` 盖上去。先把用得到的那几行小图横着放大到
/// `write` 那么宽（不取整，存进 `wide`），每个点再竖着在两行之间插、取整：和四个点一起插出来的一模一样，每个点
/// 只取两个数。大的时候按行分给画画的几个线程（[`crate::scene::share_bands`]）。
fn upsample(
    pixels: &mut [u8],
    canvas_width: usize,
    write: Rect,
    cover: &Cover,
    small: &Small,
    wide: &mut Vec<u16>,
) {
    let area = small.area;
    let columns: Vec<Tap> = (write.x..write.right())
        .map(|x| Tap::new(x - area.origin.0, area.factor, area.width))
        .collect();
    // 渐渐淡出来的那几列各混多少（一个通道一个），每行都一样。
    let weights: Vec<u16> = (write.x..write.right())
        .flat_map(|x| {
            let across = cover.ramp(x, cover.rect.x, cover.rect.right());
            [(across * 256.0) as u16; 4]
        })
        .collect();
    let row_at = |y: i32| Tap::new(y - area.origin.1, area.factor, area.height);
    let first = row_at(write.y).near;
    let last = row_at(write.bottom() - 1).far;
    let span = columns.len() * 4;
    wide.resize((last + 1 - first) * span, 0);
    for (row, out) in (first..=last).zip(wide.chunks_exact_mut(span)) {
        let line = &small.pixels[row * area.width * 4..][..area.width * 4];
        for (column, out) in columns.iter().zip(out.as_chunks_mut::<4>().0) {
            let (left, right) = (&line[column.near * 4..][..4], &line[column.far * 4..][..4]);
            // 最大 255 × 256，放得进 16 位。
            for channel in 0..4 {
                out[channel] = (u32::from(left[channel]) * (256 - column.weight)
                    + u32::from(right[channel]) * column.weight)
                    as u16;
            }
        }
    }
    let wide: &[u16] = wide;
    let stride = canvas_width * 4;
    let band_rows = (BAND_PIXELS as usize / write.width as usize).max(1);
    let rows = &mut pixels[write.y as usize * stride..write.bottom() as usize * stride];
    share_bands(rows, band_rows * stride, |band, rows| {
        let top = write.y as usize + band * band_rows;
        for (offset, line) in rows.chunks_exact_mut(stride).enumerate() {
            let y = (top + offset) as i32;
            let row = row_at(y);
            let upper = &wide[(row.near - first) * span..][..span];
            let lower = &wide[(row.far - first) * span..][..span];
            let (below, above) = (row.weight, 256 - row.weight);
            let soft = |top: u16, bottom: u16| {
                ((u32::from(top) * above + u32::from(bottom) * below + (1 << 15)) >> 16) as u8
            };
            // 盖满的那段（几乎所有像素）直接写，两头渐渐淡出来的整段混，角上一个个点按覆盖率混。
            let (even, solid) = cover.spans(y);
            let even = within(even, &(write.x..write.right()));
            let solid = within(solid, &even);
            let bytes = |span: &Range<i32>| {
                (span.start - write.x) as usize * 4..(span.end - write.x) as usize * 4
            };
            let line = &mut line[write.x as usize * 4..write.right() as usize * 4];
            let inner = bytes(&solid);
            let pairs = upper[inner.clone()].iter().zip(&lower[inner.clone()]);
            for (value, (top, bottom)) in line[inner].iter_mut().zip(pairs) {
                *value = soft(*top, *bottom);
            }
            for side in [even.start..solid.start, solid.end..even.end] {
                let side = bytes(&side);
                let pairs = upper[side.clone()].iter().zip(&lower[side.clone()]);
                let weighed = pairs.zip(&weights[side.clone()]);
                for (value, ((top, bottom), weight)) in line[side].iter_mut().zip(weighed) {
                    *value = blend(*value, soft(*top, *bottom), *weight);
                }
            }
            for x in (write.x..even.start).chain(even.end..write.right()) {
                let coverage = cover.at(x, y);
                if coverage <= 0.0 {
                    continue;
                }
                let weight = (coverage * 256.0) as u16;
                let at = (x - write.x) as usize * 4;
                for (channel, value) in line[at..at + 4].iter_mut().enumerate() {
                    let over = soft(upper[at + channel], lower[at + channel]);
                    *value = blend(*value, over, weight);
                }
            }
        }
    });
}

/// `span` 落在 `room` 里的那一段；一点都不在里面时是空的，也落在 `room` 里。
fn within(span: Range<i32>, room: &Range<i32>) -> Range<i32> {
    let start = span.start.clamp(room.start, room.end);
    start..span.end.clamp(start, room.end)
}

/// `under` 上按 `weight`（0..=256）混上 `over`（一个通道）。最大 255 × 256 + 128，16 位放得下。
fn blend(under: u8, over: u8, weight: u16) -> u8 {
    ((u16::from(under) * (256 - weight) + u16::from(over) * weight + 128) >> 8) as u8
}

/// 模糊会读到 `rect` 外面多远：重画区域要把这一圈一起包进来。
pub fn blur_reach(sigma: f32) -> i32 {
    if sigma < 0.5 {
        0
    } else {
        BlurPlan::new(sigma).reach
    }
}

/// 把画布上 `source` 那块按 `factor`×`factor` 取平均缩小进 `target`（出界的块只平均界内的像素）。按行读：
/// 一行里挨着的像素加进各自那一格，读画布是连着的。大的时候按行分给画画的几个线程。
fn downsample(
    pixels: &[u8],
    canvas_width: usize,
    source: Rect,
    factor: usize,
    target: &mut [u8],
    width: usize,
) {
    let (source_width, source_height) = (source.width as usize, source.height as usize);
    let band_rows = (BAND_PIXELS as usize / (source_width * factor)).max(1);
    share_bands(target, band_rows * width * 4, |band, out| {
        let mut sums = vec![[0u32; 4]; width];
        for (offset, out) in out.chunks_exact_mut(width * 4).enumerate() {
            let small_y = band * band_rows + offset;
            sums.fill([0; 4]);
            let rows = small_y * factor..((small_y + 1) * factor).min(source_height);
            let row_count = rows.len();
            for y in rows {
                let start = ((source.y as usize + y) * canvas_width + source.x as usize) * 4;
                let line = &pixels[start..start + source_width * 4];
                for (sum, block) in sums.iter_mut().zip(line.chunks(factor * 4)) {
                    for pixel in block.as_chunks::<4>().0 {
                        for channel in 0..4 {
                            sum[channel] += u32::from(pixel[channel]);
                        }
                    }
                }
            }
            for (small_x, (sum, out)) in sums.iter().zip(out.as_chunks_mut::<4>().0).enumerate() {
                let count = (factor.min(source_width - small_x * factor) * row_count) as u32;
                for channel in 0..4 {
                    out[channel] = ((sum[channel] + count / 2) / count) as u8;
                }
            }
        }
    });
}

/// 双线性插值在一个方向上的两个取样点和后一个点的权重（0..=256）：按行、按列各算一次复用。
struct Tap {
    near: usize,
    far: usize,
    weight: u32,
}

impl Tap {
    /// 画布上离取样区起点 `offset` 个像素的那个像素中心，落在缩小 `factor` 倍、长 `length` 的
    /// 结果里哪两格之间（出界按边上的格算）。
    fn new(offset: i32, factor: usize, length: usize) -> Self {
        let position = (offset as f32 + 0.5) / factor as f32 - 0.5;
        let floor = position.floor();
        let clamp = |value: f32| (value.max(0.0) as usize).min(length - 1);
        Self {
            near: clamp(floor),
            far: clamp(floor + 1.0),
            weight: ((position - floor) * 256.0).round() as u32,
        }
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Horizontal,
    Vertical,
}

/// 三次盒式模糊各自的半径，合起来的方差等于 σ²（盒宽取相邻的两个奇数）。
fn box_radii(sigma: f32) -> [usize; BOX_PASSES] {
    let passes = BOX_PASSES as f32;
    let ideal = (12.0 * sigma * sigma / passes + 1.0).sqrt();
    let mut lower = ideal.floor() as i32;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let upper = lower + 2;
    let lower_count = ((12.0 * sigma * sigma
        - passes * (lower * lower) as f32
        - 4.0 * passes * lower as f32
        - 3.0 * passes)
        / (-4.0 * lower as f32 - 4.0))
        .round() as i32;
    std::array::from_fn(|pass| {
        let width = if (pass as i32) < lower_count {
            lower
        } else {
            upper
        };
        (width.max(1) as usize - 1) / 2
    })
}

/// 一次盒式模糊：窗口宽 2r+1，滑动求和，出界的按边上的像素算。
fn box_pass(
    source: &[u8],
    target: &mut [u8],
    (width, height): (usize, usize),
    radius: usize,
    direction: Direction,
) {
    let (lines, length, step, line_step) = match direction {
        Direction::Horizontal => (height, width, 4, width * 4),
        Direction::Vertical => (width, height, width * 4, 4),
    };
    let window = (2 * radius + 1) as u64;
    // 用乘法代替除法：sum / window ≈ (sum · ⌊2³²/window⌋) >> 32。
    let reciprocal = (1u64 << 32) / window;
    let last = length - 1;
    for line in 0..lines {
        let base = line * line_step;
        let at = |index: usize| base + index * step;
        let mut sum = [0u64; 4];
        for offset in 0..=2 * radius {
            let index = (offset as isize - radius as isize).clamp(0, last as isize) as usize;
            for channel in 0..4 {
                sum[channel] += u64::from(source[at(index) + channel]);
            }
        }
        for index in 0..length {
            let out = at(index);
            for channel in 0..4 {
                target[out + channel] = ((sum[channel] * reciprocal + (1 << 31)) >> 32) as u8;
            }
            let leaving = index.saturating_sub(radius);
            let entering = (index + radius + 1).min(last);
            for channel in 0..4 {
                sum[channel] = sum[channel] + u64::from(source[at(entering) + channel])
                    - u64::from(source[at(leaving) + channel]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        blur_behind, blur_reach, box_pass, box_radii, downsample, BlurPlan, Direction, Frost, Tap,
    };
    use crate::corner::RoundedShape;
    use crate::raster::scale_channels;
    use crate::{Canvas, Color, Rect};

    /// 小图上四个点一起插：显卡那路的着色器就是这么算的。
    fn four_taps(small: &[u8], width: usize, column: &Tap, row: &Tap) -> [u8; 4] {
        let at = |x: usize, y: usize| (y * width + x) * 4;
        let (wx, wy) = (column.weight, row.weight);
        std::array::from_fn(|channel| {
            let mix = |left: usize, right: usize| {
                u32::from(small[left + channel]) * (256 - wx)
                    + u32::from(small[right + channel]) * wx
            };
            let top = mix(at(column.near, row.near), at(column.far, row.near));
            let bottom = mix(at(column.near, row.far), at(column.far, row.far));
            ((top * (256 - wy) + bottom * wy + (1 << 15)) >> 16) as u8
        })
    }

    #[test]
    fn widening_rows_first_lands_on_the_same_bytes_as_four_taps_also_in_bands() {
        // 够高，放大回去分成好几条给几个线程；圆角的两头按覆盖率混。
        let (canvas_width, canvas_height) = (300usize, 700usize);
        let mut pixels: Vec<u8> = (0..canvas_width * canvas_height * 4)
            .map(|index| (index * 7919 % 251) as u8)
            .collect();
        let before = pixels.clone();
        let clip = Rect::new(0, 0, canvas_width as i32, canvas_height as i32);
        let (rect, corner) = (Rect::new(10, 12, 280, 660), 14.0);
        let frost = Frost::new(9.0).tint(Color::hex(0x3a86ff), 0.6);
        let mut buffers = super::BlurBuffers::default();
        blur_behind(
            &mut pixels,
            canvas_width as i32,
            clip,
            (rect, corner, frost),
            &mut buffers,
        );

        let plan = BlurPlan::new(frost.sigma);
        assert!(plan.factor > 2, "缩得不止一半：{plan:?}");
        let source = rect.inset(-plan.reach).intersect(clip);
        let width = (source.width as usize).div_ceil(plan.factor);
        let height = (source.height as usize).div_ceil(plan.factor);
        let mut front = vec![0; width * height * 4];
        let mut back = front.clone();
        downsample(
            &before,
            canvas_width,
            source,
            plan.factor,
            &mut front,
            width,
        );
        for direction in [Direction::Horizontal, Direction::Vertical] {
            for radius in plan.radii {
                box_pass(&front, &mut back, (width, height), radius, direction);
                std::mem::swap(&mut front, &mut back);
            }
        }
        // 和画布上填一块颜色一样的混法把颜色盖在模糊好的小图上。
        let tint = Color::hex(0x3a86ff).premultiplied(0.6);
        let keep = 255 - u32::from(tint[3]);
        for pixel in front.as_chunks_mut::<4>().0 {
            *pixel = (u32::from_le_bytes(tint) + scale_channels(u32::from_le_bytes(*pixel), keep))
                .to_le_bytes();
        }
        let shape = RoundedShape::new(rect, corner, 0.0);
        for y in 0..canvas_height as i32 {
            for x in 0..canvas_width as i32 {
                let index = (y as usize * canvas_width + x as usize) * 4;
                let coverage = shape.coverage(x, y).min(1.0);
                let wanted: [u8; 4] = if coverage <= 0.0 {
                    before[index..index + 4].try_into().unwrap()
                } else {
                    let column = Tap::new(x - source.x, plan.factor, width);
                    let row = Tap::new(y - source.y, plan.factor, height);
                    let tinted = four_taps(&front, width, &column, &row);
                    let weight = (coverage * 256.0) as u32;
                    std::array::from_fn(|channel| {
                        let under = u32::from(before[index + channel]);
                        ((under * (256 - weight) + u32::from(tinted[channel]) * weight + 128) >> 8)
                            as u8
                    })
                };
                assert_eq!(pixels[index..index + 4], wanted, "({x}, {y})");
            }
        }
    }

    #[test]
    fn box_radii_add_up_to_the_wanted_spread() {
        for sigma in [1.0f32, 4.0, 10.0, 24.0] {
            let variance: f32 = box_radii(sigma)
                .iter()
                .map(|radius| {
                    let width = (2 * radius + 1) as f32;
                    (width * width - 1.0) / 12.0
                })
                .sum();
            assert!(
                (variance.sqrt() - sigma).abs() < sigma * 0.15 + 0.5,
                "σ {sigma}：实际 {}",
                variance.sqrt()
            );
        }
    }

    /// 玻璃上面的东西擦掉一块：那块重新铺底、再盖一次糊好的那一份，和没画过上面的一样（底下的没重画全，不能重新读）。
    #[test]
    fn covering_a_patch_again_restores_the_glass_under_what_was_on_it() {
        let whole = Rect::new(0, 0, 160, 120);
        let glass = Rect::new(20, 10, 90, 100);
        let frost = Frost::new(8.0).tint(Color::hex(0x3a86ff), 0.5);
        let below = |painter: &mut crate::Painter| {
            painter.fill_rect(whole, Color::hex(0xffffff));
            painter.fill_rect(Rect::new(0, 40, 160, 20), Color::hex(0x101010));
        };
        let mut canvas = Canvas::new(160, 120);
        {
            let mut painter = canvas.painter(whole);
            below(&mut painter);
            painter.blur_behind(glass, 14.0, frost);
        }
        let clear = canvas.pixels().to_vec();
        let label = Rect::new(18, 8, 40, 50);
        canvas.painter(label).fill_rect(label, Color::hex(0xe63946));
        assert_ne!(canvas.pixels(), clear);
        {
            let mut painter = canvas.painter(label);
            below(&mut painter);
            painter.blur_again(glass, 14.0, frost);
        }
        assert_eq!(canvas.pixels(), clear);
    }

    /// 边上渐渐糊开：正好在边上的几乎没动，往里一路变，过了那一段就全糊开；同一份糊好的在里面再放一块别的颜色，圆角外面
    /// 还是原来那块。
    #[test]
    fn a_feathered_glass_fades_in_from_its_edges_and_can_hold_another_pane() {
        let whole = Rect::new(0, 0, 160, 80);
        let mut canvas = Canvas::new(160, 80);
        let tint = |color| Frost::new(6.0).tint(Color::hex(color), 1.0);
        let mut painter = canvas.painter(whole);
        painter.fill_rect(whole, Color::hex(0x000000));
        let pane = Rect::new(10, 10, 60, 60);
        let haze = tint(0xffffff).feather(20.0).around(pane.inset(16));
        painter.blur_behind(Rect::new(-40, -40, 160, 160), 0.0, haze);
        drop(painter);
        assert_eq!(canvas.rgba_at(40, 40)[0], 0, "里面留给那一块，不白盖");
        let mut painter = canvas.painter(whole);
        painter.blur_again(pane, 16.0, tint(0x808080));
        drop(painter);
        let across: Vec<u8> = (90..130).map(|x| canvas.rgba_at(x, 40)[0]).collect();
        assert_eq!(across[..10], [255; 10], "离边够远的盖满");
        let fading = across[10..30].windows(2).all(|pair| pair[1] < pair[0]);
        assert!(fading, "{across:?}");
        assert!(across[29] < 12 && across[30..] == [0; 10], "{across:?}");
        assert_eq!(canvas.rgba_at(40, 40)[0], 0x80);
        assert_eq!(canvas.rgba_at(10, 10)[0], 255);
    }

    /// 黑白分界模糊以后中间是灰的、两边还是原色，圆角外面一个像素都不动。
    #[test]
    fn blur_softens_edges_inside_the_shape_only() {
        let mut canvas = Canvas::new(120, 60);
        {
            let mut painter = canvas.painter(Rect::new(0, 0, 120, 60));
            painter.fill_rect(Rect::new(0, 0, 60, 60), Color::hex(0x000000));
            painter.fill_rect(Rect::new(60, 0, 60, 60), Color::hex(0xffffff));
        }
        let before = canvas.pixels().to_vec();
        let glass = Rect::new(20, 10, 80, 40);
        canvas
            .painter(Rect::new(0, 0, 120, 60))
            .blur_behind(glass, 12.0, super::Frost::new(6.0));
        let middle = canvas.rgba_at(60, 30)[0];
        assert!((90..170).contains(&middle), "分界处应是灰的：{middle}");
        assert!(canvas.rgba_at(25, 30)[0] < 10, "离分界远的还是黑的");
        assert!(canvas.rgba_at(95, 30)[0] > 245, "离分界远的还是白的");
        // 玻璃外面、圆角外面都不动。
        for (x, y) in [(10, 30), (110, 30), (20, 10), (99, 49), (60, 5)] {
            let index = ((y * 120 + x) * 4) as usize;
            assert_eq!(
                &canvas.pixels()[index..index + 4],
                &before[index..index + 4],
                "({x}, {y})"
            );
        }
        assert!(blur_reach(6.0) > 6);
    }
}
