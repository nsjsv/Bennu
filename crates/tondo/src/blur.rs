//! 背后模糊（毛玻璃）：把一块圆角矩形底下已经画好的内容做高斯模糊。
//!
//! 用三次盒式模糊逼近高斯：每次用滑动窗口求和，计算量只和面积有关，模糊半径再大也一样快。
//! 画布里是预乘透明度的 RGBA，直接对预乘值模糊就是对的。

use crate::corner::RoundedShape;
use crate::scene::Command;
use crate::{Painter, Rect};

/// 三次盒式模糊合起来逼近标准差 σ 的高斯。
const BOX_PASSES: usize = 3;
/// 模糊到这个程度以上，先把底下那块缩小一半再模糊、模糊完放大回来：糊成这样看不出缩过，
/// 要处理的像素只剩四分之一。
const DOWNSAMPLE_FROM_SIGMA: f32 = 3.0;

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
        let factor = if sigma >= DOWNSAMPLE_FROM_SIGMA { 2 } else { 1 };
        let radii = box_radii(sigma / factor as f32);
        let reach = radii.iter().sum::<usize>() as i32 * factor as i32;
        Self {
            factor,
            radii,
            reach,
        }
    }
}

impl Painter<'_> {
    /// 把圆角矩形 `rect`（角半径 `corner`）底下已经画好的内容按标准差 `sigma` 像素模糊，圆角外面
    /// 不动。要读 `rect` 外面 [`blur_reach`] 那么宽一圈的像素：调用方要保证那一圈和它在同一次
    /// 重画里已经画好（见 [`crate::Damage::absorb`]），读到裁剪框外的部分按边上的像素延伸。
    pub fn blur_behind(&mut self, rect: Rect, corner: f32, sigma: f32) {
        if sigma >= 0.5 {
            self.record(
                rect,
                Command::Blur {
                    rect,
                    corner,
                    sigma,
                },
            );
        }
    }
}

/// 见 [`Painter::blur_behind`]：在整块画布（`canvas_width` 宽）上、只改 `clip` 里的像素。
/// `buffers` 是来回倒的两块缓冲区。
pub(crate) fn blur_behind(
    pixels: &mut [u8],
    canvas_width: i32,
    clip: Rect,
    (rect, corner, sigma): (Rect, f32, f32),
    buffers: &mut (Vec<u8>, Vec<u8>),
) {
    let write = rect.intersect(clip);
    if write.is_empty() {
        return;
    }
    let plan = BlurPlan::new(sigma);
    let source = rect.inset(-plan.reach).intersect(clip);
    let factor = plan.factor;
    let (width, height) = (
        (source.width as usize).div_ceil(factor),
        (source.height as usize).div_ceil(factor),
    );
    let canvas_width = canvas_width as usize;
    let (front, back) = buffers;
    front.resize(width * height * 4, 0);
    back.resize(width * height * 4, 0);
    downsample(pixels, canvas_width, source, factor, front, width, height);
    for radius in plan.radii {
        box_pass(front, back, (width, height), radius, Direction::Horizontal);
        std::mem::swap(front, back);
    }
    for radius in plan.radii {
        box_pass(front, back, (width, height), radius, Direction::Vertical);
        std::mem::swap(front, back);
    }
    let shape = RoundedShape::new(rect, corner, 0.0);
    let columns: Vec<Tap> = (write.x..write.right())
        .map(|x| Tap::new(x - source.x, factor, width))
        .collect();
    for y in write.y..write.bottom() {
        let row = Tap::new(y - source.y, factor, height);
        let (start, end, interior) = shape.row_interior(y);
        for (column, x) in columns.iter().zip(write.x..write.right()) {
            let coverage = if (start..end).contains(&x) {
                interior
            } else {
                shape.coverage(x, y)
            };
            if coverage <= 0.0 {
                continue;
            }
            let soft = sample(front, width, column, &row);
            let target = (y as usize * canvas_width + x as usize) * 4;
            let pixel = &mut pixels[target..target + 4];
            if coverage >= 1.0 {
                pixel.copy_from_slice(&soft);
            } else {
                let weight = (coverage * 256.0) as u32;
                for (out, value) in pixel.iter_mut().zip(soft) {
                    *out = ((u32::from(*out) * (256 - weight) + u32::from(value) * weight + 128)
                        >> 8) as u8;
                }
            }
        }
    }
}

/// 模糊会读到 `rect` 外面多远：重画区域要把这一圈一起包进来。
pub fn blur_reach(sigma: f32) -> i32 {
    if sigma < 0.5 {
        0
    } else {
        BlurPlan::new(sigma).reach
    }
}

/// 把画布上 `source` 那块按 `factor`×`factor` 取平均缩小进 `target`（出界的块只平均界内的像素）。
fn downsample(
    pixels: &[u8],
    canvas_width: usize,
    source: Rect,
    factor: usize,
    target: &mut [u8],
    width: usize,
    height: usize,
) {
    for small_y in 0..height {
        for small_x in 0..width {
            let mut sum = [0u32; 4];
            let mut count = 0;
            for dy in 0..factor {
                let y = small_y * factor + dy;
                if y >= source.height as usize {
                    break;
                }
                for dx in 0..factor {
                    let x = small_x * factor + dx;
                    if x >= source.width as usize {
                        break;
                    }
                    let index =
                        ((source.y as usize + y) * canvas_width + source.x as usize + x) * 4;
                    for channel in 0..4 {
                        sum[channel] += u32::from(pixels[index + channel]);
                    }
                    count += 1;
                }
            }
            let out = (small_y * width + small_x) * 4;
            for channel in 0..4 {
                target[out + channel] = ((sum[channel] + count / 2) / count) as u8;
            }
        }
    }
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

fn sample(blurred: &[u8], width: usize, column: &Tap, row: &Tap) -> [u8; 4] {
    let at = |x: usize, y: usize| (y * width + x) * 4;
    let (top_left, top_right) = (at(column.near, row.near), at(column.far, row.near));
    let (bottom_left, bottom_right) = (at(column.near, row.far), at(column.far, row.far));
    let (wx, wy) = (column.weight, row.weight);
    std::array::from_fn(|channel| {
        let mix = |left: usize, right: usize| {
            u32::from(blurred[left + channel]) * (256 - wx)
                + u32::from(blurred[right + channel]) * wx
        };
        let value = mix(top_left, top_right) * (256 - wy) + mix(bottom_left, bottom_right) * wy;
        ((value + (1 << 15)) >> 16) as u8
    })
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
    use super::{blur_reach, box_radii};
    use crate::{Canvas, Color, Rect};

    fn pixel(canvas: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let index = ((y * canvas.width() + x) * 4) as usize;
        canvas.pixels()[index..index + 4].try_into().unwrap()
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
            .blur_behind(glass, 12.0, 6.0);
        let middle = pixel(&canvas, 60, 30)[0];
        assert!((90..170).contains(&middle), "分界处应是灰的：{middle}");
        assert!(pixel(&canvas, 25, 30)[0] < 10, "离分界远的还是黑的");
        assert!(pixel(&canvas, 95, 30)[0] > 245, "离分界远的还是白的");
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
