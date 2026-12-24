//! 视频的亮度、色度两层各自缩到要画的大小：一行一行出，出来的是浮点的采样值（还没换颜色）。
//!
//! 横着缩好的行只留竖着那几行要用的，都在处理器的缓存里；整块整块地缩要来回搬内存。用浮点是因为后面换颜色也是浮点，
//! 不用取整再展开。放大、缩小都用 Catmull-Rom，缩小时按倍数放宽，不闪、没有摩尔纹。

use super::SampleDepth;

/// 核往两边够到几个采样；缩小时按倍数放宽。
const KERNEL_REACH: f64 = 2.0;
/// 四个四个地乘加：编译器正好排成一个向量。
const LANE: usize = 4;

/// 一层：`PARTS` 个数一组（亮度 1 个，色度的 Cb、Cr 2 个）。
#[derive(Clone, Copy)]
pub(super) struct Plane<'a, const PARTS: usize> {
    pub(super) bytes: &'a [u8],
    pub(super) depth: SampleDepth,
    pub(super) width: usize,
    pub(super) height: usize,
}

/// 一根轴怎么缩：每个输出采样从哪个源采样起、连着 `reach` 个各乘多少。
struct Axis {
    reach: usize,
    /// 可能在边外（负的、过了末尾），那里算边上那个采样。
    first: Vec<isize>,
    weights: Vec<f32>,
    /// 一个对一个，不用缩。
    straight: bool,
}

impl Axis {
    /// `length` 个源采样缩成 `count` 个，画面的边落在第 `start` 个采样上。
    fn new(length: usize, start: f64, count: usize) -> Self {
        let step = length as f64 / count as f64;
        let spread = step.max(1.0);
        let reach = ((2.0 * KERNEL_REACH * spread).ceil() as usize).next_multiple_of(LANE);
        let mut first = Vec::with_capacity(count);
        let mut weights = Vec::with_capacity(count * reach);
        for at in 0..count {
            let center = start + (at as f64 + 0.5) * step - 0.5;
            let from = (center - KERNEL_REACH * spread).floor() + 1.0;
            let shares = (0..reach).map(|k| catmull_rom((from + k as f64 - center) / spread));
            let total: f64 = shares.clone().sum();
            weights.extend(shares.map(|share| (share / total) as f32));
            first.push(from as isize);
        }
        Self {
            reach,
            first,
            weights,
            straight: length == count && start == 0.0,
        }
    }

    fn weights_of(&self, at: usize) -> &[f32] {
        &self.weights[at * self.reach..][..self.reach]
    }
}

fn catmull_rom(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

/// 一层缩到 `width × height`：两根轴的系数算一次，几个线程共用。
pub(super) struct Scaling<'a, const PARTS: usize> {
    plane: Plane<'a, PARTS>,
    across: Axis,
    down: Axis,
}

impl<'a, const PARTS: usize> Scaling<'a, PARTS> {
    /// 画面的左边落在第 `left` 个采样上。
    pub(super) fn new(plane: Plane<'a, PARTS>, left: f64, width: usize, height: usize) -> Self {
        Self {
            plane,
            across: Axis::new(plane.width, left, width),
            down: Axis::new(plane.height, 0.0, height),
        }
    }

    /// 从第 `first` 行起往下一行行地出。
    pub(super) fn rows_from(&self, first: usize) -> Rows<'_, 'a, PARTS> {
        let width = self.across.first.len();
        Rows {
            scaling: self,
            next: first,
            source: [const { Vec::new() }; PARTS],
            kept: std::array::from_fn(|_| vec![0.0; self.down.reach * width]),
            ready: self.source_row(self.down.first[first]),
            scaled: std::array::from_fn(|_| vec![0.0; width]),
        }
    }

    fn source_row(&self, row: isize) -> usize {
        row.clamp(0, self.plane.height as isize - 1) as usize
    }
}

pub(super) struct Rows<'s, 'a, const PARTS: usize> {
    scaling: &'s Scaling<'a, PARTS>,
    /// 下一次出第几行。
    next: usize,
    /// 正在横着缩的那一行源采样，两头补了边。
    source: [Vec<f32>; PARTS],
    /// 横着缩好的源行，轮着放：第 `r` 行在第 `r % reach` 格。
    kept: [Vec<f32>; PARTS],
    /// 源行缩到了第几行（不含）。
    ready: usize,
    scaled: [Vec<f32>; PARTS],
}

impl<const PARTS: usize> Rows<'_, '_, PARTS> {
    pub(super) fn next_row(&mut self) -> &[Vec<f32>; PARTS] {
        let (scaling, at) = (self.scaling, self.next);
        let down = &scaling.down;
        self.next += 1;
        let first = down.first[at];
        let last = scaling.source_row(first + down.reach as isize - 1);
        while self.ready <= last {
            self.keep(self.ready);
            self.ready += 1;
        }
        let width = scaling.across.first.len();
        for (kept, scaled) in self.kept.iter().zip(&mut self.scaled) {
            let kept_row =
                |row: isize| &kept[scaling.source_row(row) % down.reach * width..][..width];
            if down.straight {
                scaled.copy_from_slice(kept_row(at as isize));
                continue;
            }
            scaled.fill(0.0);
            for (lane, weights) in down.weights_of(at).as_chunks::<LANE>().0.iter().enumerate() {
                let from = first + (lane * LANE) as isize;
                let rows = std::array::from_fn(|k| kept_row(from + k as isize));
                add_rows(rows, *weights, scaled);
            }
        }
        &self.scaled
    }

    /// 横着缩第 `row` 行源采样，放进留着的那几行。
    fn keep(&mut self, row: usize) {
        let across = &self.scaling.across;
        self.scaling.plane.read(row, across.reach, &mut self.source);
        let width = across.first.len();
        let place = row % self.scaling.down.reach * width;
        for (source, kept) in self.source.iter().zip(&mut self.kept) {
            let kept = &mut kept[place..][..width];
            if across.straight {
                kept.copy_from_slice(&source[across.reach..][..width]);
            } else {
                scale_across(source, across, kept);
            }
        }
    }
}

impl<const PARTS: usize> Plane<'_, PARTS> {
    /// 第 `row` 行按 `PARTS` 拆开，两头各把边上那个采样重复 `margin` 遍。
    fn read(&self, row: usize, margin: usize, parts: &mut [Vec<f32>; PARTS]) {
        let length = self.width * PARTS * self.depth.bytes();
        let stored = &self.bytes[row * length..][..length];
        for (part, line) in parts.iter_mut().enumerate() {
            line.clear();
            line.resize(margin, 0.0);
            match self.depth {
                SampleDepth::Eight => {
                    let samples = stored.as_chunks::<PARTS>().0.iter();
                    line.extend(samples.map(|sample| f32::from(sample[part])));
                }
                SampleDepth::Sixteen => {
                    let samples = stored.as_chunks::<2>().0.as_chunks::<PARTS>().0.iter();
                    line.extend(samples.map(|sample| f32::from(u16::from_le_bytes(sample[part]))));
                }
            }
            let (first, last) = (line[margin], line[line.len() - 1]);
            line[..margin].fill(first);
            line.resize(line.len() + margin, last);
        }
    }
}

/// `source` 两头各补了 `reach` 个。常见的几种宽度（放大、缩到一半左右、缩到四分之一左右）各编一份，里面的循环次数是定的。
fn scale_across(source: &[f32], across: &Axis, scaled: &mut [f32]) {
    match across.reach / LANE {
        1 => scale_lanes::<1>(source, across, scaled),
        2 => scale_lanes::<2>(source, across, scaled),
        3 => scale_lanes::<3>(source, across, scaled),
        4 => scale_lanes::<4>(source, across, scaled),
        _ => {
            let weights = across.weights.chunks_exact(across.reach);
            for ((first, weights), scaled) in across.first.iter().zip(weights).zip(scaled) {
                let from = &source[(first + across.reach as isize) as usize..][..weights.len()];
                *scaled = weighed(from.as_chunks().0, weights.as_chunks().0);
            }
        }
    }
}

fn scale_lanes<const LANES: usize>(source: &[f32], across: &Axis, scaled: &mut [f32]) {
    let weights = across.weights.as_chunks::<LANE>().0.as_chunks::<LANES>().0;
    for ((first, weights), scaled) in across.first.iter().zip(weights).zip(scaled) {
        let from = &source[(first + (LANES * LANE) as isize) as usize..];
        let samples: &[[f32; LANE]; LANES] = from
            .as_chunks::<LANE>()
            .0
            .first_chunk()
            .expect("两头补过边");
        *scaled = weighed(samples, weights);
    }
}

#[inline(always)]
fn weighed(samples: &[[f32; LANE]], weights: &[[f32; LANE]]) -> f32 {
    let mut sums = [0.0; LANE];
    for (samples, weights) in samples.iter().zip(weights) {
        for at in 0..LANE {
            sums[at] += samples[at] * weights[at];
        }
    }
    (sums[0] + sums[2]) + (sums[1] + sums[3])
}

fn add_rows(rows: [&[f32]; LANE], weights: [f32; LANE], sum: &mut [f32]) {
    let [a, b, c, d] = rows.map(|row| &row[..sum.len()]);
    for at in 0..sum.len() {
        sum[at] +=
            a[at] * weights[0] + b[at] * weights[1] + c[at] * weights[2] + d[at] * weights[3];
    }
}
