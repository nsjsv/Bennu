//! 画的时候才缩的图片（[`crate::Painter::draw_image_region`]）：画到哪几行缩哪几行，不另存一张。横竖都按双线性取，缩小时一个
//! 像素里均匀取几点平均，和显卡那一路（tondo-gpu 的 `sprites.wgsl`）一样。每个像素只按自己在整块里的位置算，条怎么切、
//! 只重画哪一块，画出来都一样。

use std::ops::Range;
use std::sync::OnceLock;

use crate::corner::CornerMask;
use crate::image::{Image, Laid};
use crate::raster::Raster;
use crate::Rect;

/// 要画的：`image` 的 `region`（按它的像素算的 x、y、宽、高，在它里面）画成 `rect` 那么大。
pub(crate) struct ImageRegion {
    pub(crate) image: Image,
    pub(crate) region: [f64; 4],
    pub(crate) rect: Rect,
    /// 每一列从原图的哪几列混：几条一起画，算一次共用。
    columns: OnceLock<Columns>,
}

struct Columns {
    first: Vec<u32>,
    /// 一列接一列，每列 `span` 份。
    shares: Vec<u16>,
    span: usize,
}

/// 横着或者竖着：原图 `length` 个像素里从 `from` 起的几个画成几个，每一个从原图的哪几个混。
struct Axis {
    length: usize,
    from: f64,
    /// 画出来的一个跨原图几个。
    step: f64,
    /// 一个里均匀取几点。
    dots: usize,
    /// 一共碰到连着的几个：取的几点跨 `step` 个，双线性再多一个。
    span: usize,
}

/// 各份加起来：8 位的颜色乘上它正好放得进 16 位。
const WHOLE: u16 = 256;

/// 一个像素，四个通道各 16 位：乘了份再加不用来回换。
type Wide = [u16; 4];

impl Axis {
    fn new(length: u32, (from, taken): (f64, f64), drawn: i32) -> Self {
        let step = taken / f64::from(drawn);
        let dots = (step - 0.01).ceil().max(1.0) as usize;
        let length = length as usize;
        Self {
            length,
            from,
            step,
            dots,
            span: (dots + 1).min(length),
        }
    }

    /// 画出来的第 `index` 个里取的第 `dot` 点在原图的哪里（第 i 个的中间是 i）。
    fn dot(&self, index: i32, dot: usize) -> f64 {
        let within = (dot as f64 + 0.5) / self.dots as f64;
        self.from + (f64::from(index) + within) * self.step - 0.5
    }

    /// 第 `index` 个从原图的第几个开始碰，连着碰 `span` 个。
    fn first(&self, index: i32) -> usize {
        let first = self.dot(index, 0).floor().max(0.0) as usize;
        first.min(self.length - self.span)
    }

    /// 第 `index` 个碰到的那几个各占几份，加起来是 [`WHOLE`]（取整差的给最重的那个）。
    fn share(&self, index: i32, shares: &mut [u16]) {
        let first = self.first(index);
        shares.fill(0);
        let each = f64::from(WHOLE) / self.dots as f64;
        for at in (0..self.dots).map(|dot| self.dot(index, dot)) {
            let low = at.floor();
            let far = at - low;
            for (pixel, part) in [(low, 1.0 - far), (low + 1.0, far)] {
                // 边上再往外的还是最边上那一个。
                let pixel = (pixel.max(0.0) as usize).clamp(first, first + self.span - 1);
                shares[pixel - first] += (part * each).round() as u16;
            }
        }
        let total: u16 = shares.iter().sum();
        let heaviest = shares.iter_mut().max().expect("至少碰到一个");
        *heaviest = *heaviest + WHOLE - total;
    }
}

impl ImageRegion {
    pub(crate) fn new(image: Image, region: [f64; 4], rect: Rect) -> Self {
        Self {
            image,
            region,
            rect,
            columns: OnceLock::new(),
        }
    }

    fn columns(&self) -> &Columns {
        self.columns.get_or_init(|| {
            let [left, _, width, _] = self.region;
            let axis = Axis::new(self.image.width(), (left, width), self.rect.width);
            let drawn = self.rect.width as usize;
            let mut shares = vec![0; drawn * axis.span];
            for (index, shares) in shares.chunks_mut(axis.span).enumerate() {
                axis.share(index as i32, shares);
            }
            Columns {
                first: (0..self.rect.width)
                    .map(|index| axis.first(index) as u32)
                    .collect(),
                shares,
                span: axis.span,
            }
        })
    }
}

/// 挨着的几行（`rows`，每行 `stride` 个字节）按各自的份混成一行，取每行从 `from` 个字节起的那一段。
fn mix_down(rows: &[u8], stride: usize, from: usize, shares: &[u16], mixed: &mut [Wide]) {
    // 一小段一小段算：算到一半的和要读的几行都留在最快的那级缓存里。
    const PIECE: usize = 1024;
    for (index, piece) in mixed.chunks_mut(PIECE).enumerate() {
        let sums = piece.as_flattened_mut();
        sums.fill(WHOLE / 2);
        for (row, share) in shares.iter().enumerate() {
            let row = &rows[row * stride + from + index * PIECE * 4..][..sums.len()];
            for (sum, channel) in sums.iter_mut().zip(row) {
                *sum += u16::from(*channel) * share;
            }
        }
        for sum in sums {
            *sum >>= 8;
        }
    }
}

/// 一行里横着混：`row` 从原图第 `from` 个像素开始，画出来的是第 `drawn` 列那些。
fn mix_across(
    row: &[Wide],
    from: usize,
    columns: &Columns,
    drawn: Range<usize>,
    line: &mut [Wide],
) {
    let shares = &columns.shares[drawn.start * columns.span..];
    let firsts = columns.first[drawn].iter();
    let line = line.iter_mut().zip(firsts);
    // 放大时（像素最多）只混两个：个数写死快得多。
    match columns.span {
        2 => mix_each(row, from, shares.as_chunks::<2>().0.iter(), line),
        3 => mix_each(row, from, shares.as_chunks::<3>().0.iter(), line),
        span => mix_each(row, from, shares.chunks_exact(span), line),
    }
}

#[inline(always)]
fn mix_each<'a, Shares: AsRef<[u16]> + ?Sized + 'a>(
    row: &[Wide],
    from: usize,
    shares: impl Iterator<Item = &'a Shares>,
    line: impl Iterator<Item = (&'a mut Wide, &'a u32)>,
) {
    for ((out, first), shares) in line.zip(shares) {
        let shares = shares.as_ref();
        let near = &row[*first as usize - from..][..shares.len()];
        let mut sum = [WHOLE / 2; 4];
        for (pixel, share) in near.iter().zip(shares) {
            for channel in 0..4 {
                sum[channel] += pixel[channel] * share;
            }
        }
        *out = sum;
    }
}

impl Raster<'_> {
    /// 见 [`crate::Painter::draw_image_region`]；`corners` 是 `frame` 的圆角的覆盖率表，没有圆角时没有。
    pub(crate) fn draw_image_region(
        &mut self,
        drawn: &ImageRegion,
        frame: Rect,
        corners: Option<&CornerMask>,
    ) {
        let (image, rect) = (&drawn.image, drawn.rect);
        let area = rect.intersect(frame).intersect(self.clip);
        if area.is_empty() {
            return;
        }
        let shown = (area.x - rect.x) as usize..(area.right() - rect.x) as usize;
        let columns = drawn.columns();
        let from = columns.first[shown.start] as usize;
        let to = columns.first[shown.end - 1] as usize + columns.span;
        let [_, top, _, height] = drawn.region;
        let axis = Axis::new(image.height(), (top, height), rect.height);
        let stride = image.width() as usize * 4;
        let mut shares = vec![0; axis.span];
        let mut row = vec![Wide::default(); to - from];
        let mut mixed = vec![Wide::default(); shown.len()];
        let mut line = vec![0; shown.len() * 4];
        for y in area.y..area.bottom() {
            let index = y - rect.y;
            axis.share(index, &mut shares);
            let rows = &image.premultiplied_pixels()[axis.first(index) * stride..];
            mix_down(rows, stride, from * 4, &shares, &mut row);
            mix_across(&row, from, columns, shown.clone(), &mut mixed);
            for (channel, sum) in line.iter_mut().zip(mixed.as_flattened()) {
                *channel = (sum >> 8) as u8;
            }
            let laid = Laid {
                placed: Rect::new(area.x, y, area.width, 1),
                data: &line,
                opaque: image.is_opaque(),
            };
            self.lay(&laid, frame, corners);
        }
    }
}
