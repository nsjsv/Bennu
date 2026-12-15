//! 圆角矩形的柔和阴影：直接算「圆角矩形做高斯模糊」在每个像素上的值，不真的去模糊。
//!
//! 公式沿 y 方向对高斯核取 4 个样本，每个样本在 x 方向用误差函数求圆角矩形那一行的积分。
//! 离四个角足够远的地方，阴影只和到那条边的距离有关，按行、按列各算一次复用，
//! 逐像素的完整计算只落在四个角附近。形状比阴影大时四个角查一张共用的表；形状小、阴影宽
//! （对话框这种）时角连成一片查不了表，这时一行里隔几个像素算一次、中间按直线补
//! （[`SmoothRows`]），上下对称的两行只算一次。

use std::sync::Arc;

use rayon::prelude::*;

use crate::corner::RoundedShape;
use crate::raster::Raster;
use crate::scene::Command;
use crate::{Color, Painter, Rect};

/// 高斯核在 3σ 以外的贡献可以忽略。
const REACH_IN_SIGMAS: f32 = 3.0;

impl Painter<'_> {
    /// 画 `caster` 往下错开 `drop` 像素的阴影。`caster` 里面会被调用方随后画的不透明形状盖住，
    /// 不必算：一大块卡片的阴影只算露在卡片外面的那一圈。
    pub fn draw_shadow(&mut self, caster: Rect, drop: i32, radius: f32, sigma: f32, color: Color) {
        if sigma <= 0.0 || color.a <= 0.0 {
            return;
        }
        let mut field = ShadowField::new(caster, drop, radius, sigma);
        let reach = field.bounds();
        if !reach.intersects(self.clip()) {
            return;
        }
        if field.corners_stand_alone() {
            field.corners = Some(self.caches.shadow_corner(field.profile.corner, sigma));
        }
        // 浓度落到 1/255 一档，每档的预乘颜色先算好：大阴影一圈几十万个像素，不用每个都换算。
        let levels: [[u8; 4]; 256] =
            std::array::from_fn(|level| color.premultiplied(level as f32 / 255.0));
        self.record(
            reach,
            Command::Shadow {
                field: Box::new(field),
                color,
                levels: Arc::new(levels),
            },
        );
    }
}

impl Raster<'_> {
    pub(crate) fn draw_shadow(&mut self, field: &ShadowField, levels: &[[u8; 4]; 256]) {
        let area = field.bounds().intersect(self.clip);
        field.for_each(area, |x, y, run, value| {
            let level = (value * 255.0 + 0.5) as usize;
            match (level, run) {
                (0, _) => {}
                (_, 1) => self.blend_pixel(x, y, levels[level.min(255)]),
                _ => self.fill_span(y, x, x + run, levels[level.min(255)]),
            }
        });
    }
}

/// 圆角矩形阴影在每个像素上的浓度。
pub(crate) struct ShadowField {
    shape: Rect,
    center: (f32, f32),
    half: (f32, f32),
    /// 离角落这么远以后，角的形状对阴影没有影响。
    corner_zone: f32,
    /// 投下阴影的形状：它整个盖住的像素会被它自己画上，不算。
    caster: RoundedShape,
    profile: ShadowProfile,
    /// 四个角共用的浓度表（形状够大时才有）。
    corners: Option<Arc<CornerShade>>,
}

impl ShadowField {
    /// `caster` 投下、往下错开 `drop` 像素的阴影。
    pub(crate) fn new(caster: Rect, drop: i32, radius: f32, sigma: f32) -> Self {
        let shape = caster.translate(0, drop);
        let half = (shape.width as f32 / 2.0, shape.height as f32 / 2.0);
        let corner = radius.min(half.0).min(half.1).max(0.0);
        Self {
            shape,
            center: (shape.x as f32 + half.0, shape.y as f32 + half.1),
            half,
            corner_zone: corner + sigma * REACH_IN_SIGMAS,
            caster: RoundedShape::new(caster, radius, 0.0),
            corners: None,
            profile: ShadowProfile {
                half,
                corner,
                sigma,
            },
        }
    }

    /// 给别的画法看的：错开以后的形状、它的角半径、σ、投影子的形状。
    pub(crate) fn params(&self) -> (Rect, f32, f32, &RoundedShape) {
        (
            self.shape,
            self.profile.corner,
            self.profile.sigma,
            &self.caster,
        )
    }

    /// 形状够大，每个角都够不着对面的边：角上的浓度只看离最近两条边多远，能查表。
    fn corners_stand_alone(&self) -> bool {
        let span = self.corner_zone + self.profile.sigma * REACH_IN_SIGMAS;
        self.half.0 > span && self.half.1 > span
    }

    /// 阴影会盖到的范围。
    pub(crate) fn bounds(&self) -> Rect {
        shadow_bounds(self.shape, self.profile.sigma)
    }

    /// 对 `area` 里每段要算的像素调用 `visit(x, y, 个数, 浓度)`：从 `(x, y)` 起往右这么多个像素
    /// 浓度相同（直边外面的整段一次给出），其余一个一个给。形状里面会被盖住的那段跳过。
    pub(crate) fn for_each(&self, area: Rect, mut visit: impl FnMut(i32, i32, i32, f32)) {
        let mut column_values = vec![f32::NAN; area.width.max(0) as usize];
        let mut smooth = SmoothRows::new(self);
        // 离左右两边都超过角的范围的那段：浓度只看这一行。
        let straight = self.half.0 - self.corner_zone;
        let straight_from = (self.center.0 - straight - 0.5).ceil() as i32;
        let straight_to = (self.center.0 + straight - 0.5).floor() as i32 + 1;
        for y in area.y..area.bottom() {
            let local_y = y as f32 + 0.5 - self.center.1;
            // 投影的形状整个盖住的那段跳过，只走两头：大卡片的阴影只算露在外面的一圈。
            let (skip_from, skip_to) = match self.caster.row_between_corners(y) {
                (start, end, coverage) if coverage >= 1.0 => (start, end),
                _ => (area.right(), area.right()),
            };
            let parts = [
                (area.x, area.right().min(skip_from)),
                (skip_to.max(area.x), area.right()),
            ];
            for (from, to) in parts {
                let run_from = straight_from.clamp(from, to.max(from));
                let run_to = straight_to.clamp(run_from, to.max(run_from));
                if run_to > run_from {
                    visit(
                        run_from,
                        y,
                        run_to - run_from,
                        self.profile.value(0.0, local_y),
                    );
                }
                for x in (from..run_from).chain(run_to..to) {
                    let local_x = x as f32 + 0.5 - self.center.0;
                    let value = if local_y.abs() <= self.half.1 - self.corner_zone {
                        let cached = &mut column_values[(x - area.x) as usize];
                        if cached.is_nan() {
                            *cached = self.profile.value(local_x, 0.0);
                        }
                        *cached
                    } else {
                        // 像素中心离两条边的距离都是半整数，加半个像素就是表里的格子。
                        let tx = (local_x.abs() - self.half.0 + 0.5).round() as i32;
                        let ty = (local_y.abs() - self.half.1 + 0.5).round() as i32;
                        match self.corners.as_ref().and_then(|table| table.value(tx, ty)) {
                            Some(value) => value,
                            None => smooth.value(&self.profile, x, local_y),
                        }
                    };
                    visit(x, y, 1, value);
                }
            }
        }
    }
}

/// 查不了角上的表时，一行一行按间隔算、中间按直线补的浓度。阴影在一行里很平滑：浓度对 x 的
/// 二阶导不超过约 0.5/σ²，间隔取 σ/6 时补出来的和逐点算的差不到 0.002（半档是 0.002），画出来
/// 一样；σ 小于 12 像素时间隔是 1，就是逐点算。上下对称的两行（离中心一样远）共用一行。
/// 样本按阴影自己的范围排（不按这次要画的那块）：只重画一小块时补出来的和整个画的一模一样。
struct SmoothRows {
    stride: i32,
    /// 第一个样本在哪一列（阴影范围的左边）、阴影中心在哪。
    left: i32,
    center: f32,
    /// 按离中心多远（向下取整）存的各行样本，还没算的是 NaN。
    rows: Vec<Vec<f32>>,
    samples: usize,
}

impl SmoothRows {
    fn new(field: &ShadowField) -> Self {
        let stride = ((field.profile.sigma / 6.0).floor() as i32).clamp(1, 8);
        let bounds = field.bounds();
        Self {
            stride,
            left: bounds.x,
            center: field.center.0,
            rows: Vec::new(),
            samples: (bounds.width.max(0) / stride + 2) as usize,
        }
    }

    fn value(&mut self, profile: &ShadowProfile, x: i32, local_y: f32) -> f32 {
        let row = local_y.abs().floor() as usize;
        if self.rows.len() <= row {
            self.rows.resize_with(row + 1, Vec::new);
        }
        let samples = &mut self.rows[row];
        if samples.is_empty() {
            samples.resize(self.samples, f32::NAN);
        }
        let offset = x - self.left;
        let (index, within) = ((offset / self.stride) as usize, offset % self.stride);
        // 阴影范围外面（调用的人给的范围比阴影大）没有样本，逐点算（反正接近 0）。
        if offset < 0 || index + 1 >= samples.len() {
            return profile.value(x as f32 + 0.5 - self.center, local_y.abs());
        }
        let mut sample = |index: usize| {
            if samples[index].is_nan() {
                let x = self.left + index as i32 * self.stride;
                samples[index] = profile.value(x as f32 + 0.5 - self.center, local_y.abs());
            }
            samples[index]
        };
        let start = sample(index);
        if within == 0 {
            return start;
        }
        let t = within as f32 / self.stride as f32;
        start + (sample(index + 1) - start) * t
    }
}

/// 大形状一个角上的阴影浓度表。形状比阴影够得着的范围大时，角里一点的浓度只取决于它离最近的
/// 两条边多远，四个角是同一张表的镜像：按圆角和 σ 算一次存起来，整窗重画时角上不用每个像素
/// 再积分（一个大卡片的四个角要几万次）。
pub(crate) struct CornerShade {
    /// 表里第一格离边多远（像素中心到边的距离加半个像素，负数在形状里面）。
    low: i32,
    size: i32,
    values: Box<[f32]>,
}

impl CornerShade {
    pub(crate) fn new(corner: f32, sigma: f32) -> Self {
        let reach = sigma * REACH_IN_SIGMAS;
        let zone = corner + reach;
        let low = -(zone.ceil() as i32);
        let size = (reach.ceil() as i32 + 1) - low + 1;
        // 大到对面的边怎么也够不着的形状：按它算出来的就是只有这一个角时的浓度。
        let far = 4.0 * (zone + reach) + 1.0;
        let profile = ShadowProfile {
            half: (far, far),
            corner,
            sigma,
        };
        let value_at = |index: i32| {
            let (tx, ty) = (low + index % size, low + index / size);
            profile.value(far + tx as f32 - 0.5, far + ty as f32 - 0.5)
        };
        // 窗口卡片那么大的阴影一张表四万多格、要两毫秒，正赶在第一帧：分给画的那几个线程算。
        let values = match crate::scene::pool() {
            Some(pool) => pool.install(|| (0..size * size).into_par_iter().map(value_at).collect()),
            None => (0..size * size).map(value_at).collect(),
        };
        Self { low, size, values }
    }

    fn value(&self, tx: i32, ty: i32) -> Option<f32> {
        let (column, row) = (tx - self.low, ty - self.low);
        let inside = (0..self.size).contains(&column) && (0..self.size).contains(&row);
        inside.then(|| self.values[(row * self.size + column) as usize])
    }
}

struct ShadowProfile {
    half: (f32, f32),
    corner: f32,
    sigma: f32,
}

impl ShadowProfile {
    /// 以形状中心为原点的点上的阴影浓度（0..=1）。
    fn value(&self, x: f32, y: f32) -> f32 {
        let low = y - self.half.1;
        let high = y + self.half.1;
        let reach = self.sigma * REACH_IN_SIGMAS;
        let start = (-reach).clamp(low, high);
        let end = reach.clamp(low, high);
        let step = (end - start) / 4.0;
        let mut sample = start + step * 0.5;
        let mut total = 0.0;
        for _ in 0..4 {
            total += self.row_coverage(x, y - sample) * gaussian(sample, self.sigma) * step;
            sample += step;
        }
        total.clamp(0.0, 1.0)
    }

    /// 圆角矩形在高度 `y` 那一行，经 x 方向模糊后在 `x` 处的值。
    fn row_coverage(&self, x: f32, y: f32) -> f32 {
        let delta = (self.half.1 - self.corner - y.abs()).min(0.0);
        let curved =
            self.half.0 - self.corner + (self.corner * self.corner - delta * delta).max(0.0).sqrt();
        let scale = std::f32::consts::FRAC_1_SQRT_2 / self.sigma;
        let left = 0.5 + 0.5 * erf((x - curved) * scale);
        let right = 0.5 + 0.5 * erf((x + curved) * scale);
        right - left
    }
}

fn gaussian(x: f32, sigma: f32) -> f32 {
    const SQRT_TAU: f32 = 2.506_628_3;
    (-(x * x) / (2.0 * sigma * sigma)).exp() / (SQRT_TAU * sigma)
}

/// 误差函数的有理近似（最大误差约 5e-4），阴影用够了。
fn erf(x: f32) -> f32 {
    let sign = x.signum();
    let magnitude = x.abs();
    let t =
        1.0 + (0.278_393 + (0.230_389 + 0.078_108 * magnitude * magnitude) * magnitude) * magnitude;
    let t2 = t * t;
    sign - sign / (t2 * t2)
}

/// 阴影在画布上会盖到的范围，重画区域碰到它时才需要重画阴影。
pub fn shadow_bounds(shape: Rect, sigma: f32) -> Rect {
    shape.inset(-((sigma * REACH_IN_SIGMAS).ceil() as i32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Canvas;

    fn alpha_at(canvas: &Canvas, x: u32, y: u32) -> u8 {
        canvas.pixels()[((y * canvas.width() + x) * 4 + 3) as usize]
    }

    #[test]
    fn shadow_fades_with_distance_and_matches_along_straight_edges() {
        let mut canvas = Canvas::new(200, 120);
        let shape = Rect::new(40, 30, 120, 60);
        canvas
            .painter(canvas.bounds())
            .draw_shadow(shape, 0, 12.0, 6.0, Color::hex(0x000000));
        let near = alpha_at(&canvas, 100, 92);
        let far = alpha_at(&canvas, 100, 104);
        assert!(near > far && far > 0, "离边越远越淡：{near} → {far}");
        // 直边上按行复用的值和逐像素算的一致：同一行、不同 x 处相同。
        assert_eq!(alpha_at(&canvas, 80, 92), alpha_at(&canvas, 120, 92));
        assert_eq!(alpha_at(&canvas, 100, 60), 0, "形状里面不画");
    }

    #[test]
    fn a_dropped_shadow_skips_what_its_caster_covers() {
        let mut canvas = Canvas::new(200, 160);
        let caster = Rect::new(40, 30, 120, 80);
        canvas
            .painter(canvas.bounds())
            .draw_shadow(caster, 10, 12.0, 6.0, Color::hex(0x000000));
        // 卡片里面靠上那条（阴影形状外面、卡片里面）被卡片盖住，不画；露在卡片下面的那条画。
        assert_eq!(alpha_at(&canvas, 100, 35), 0);
        assert_eq!(alpha_at(&canvas, 41, 70), 0, "卡片左边里面也不画");
        assert!(alpha_at(&canvas, 100, 115) > 0);
    }

    #[test]
    fn the_shared_corner_table_matches_integrating_each_pixel() {
        let caster = Rect::new(100, 100, 600, 400);
        let mut field = ShadowField::new(caster, 4, 16.0, 14.0);
        assert!(field.corners_stand_alone());
        let direct: Vec<(i32, i32, f32)> = collect(&field);
        field.corners = Some(Arc::new(CornerShade::new(16.0, 14.0)));
        for ((x, y, table), (_, _, exact)) in collect(&field).into_iter().zip(direct) {
            assert!(
                (table - exact).abs() < 0.5 / 255.0,
                "({x}, {y})：查表 {table}，逐点 {exact}"
            );
        }
    }

    #[test]
    fn a_wide_shadow_on_a_small_shape_matches_integrating_each_pixel() {
        // 对话框那样：卡片不大、阴影很宽，四个角连成一片，查不了表，按间隔算、中间补。
        let field = ShadowField::new(Rect::new(200, 200, 440, 160), 8, 32.0, 48.0);
        assert!(!field.corners_stand_alone());
        let center = field.center;
        let mut worst = 0.0_f32;
        field.for_each(field.bounds(), |x, y, run, value| {
            for x in x..x + run {
                let exact = field
                    .profile
                    .value(x as f32 + 0.5 - center.0, y as f32 + 0.5 - center.1);
                worst = worst.max((value - exact).abs());
            }
        });
        assert!(worst < 0.5 / 255.0, "最大差 {worst}");
        // 只画一小块（重画时）和整个画时同一个像素一样。
        let mut whole = std::collections::HashMap::new();
        field.for_each(field.bounds(), |x, y, run, value| {
            whole.extend((x..x + run).map(|x| ((x, y), value)));
        });
        field.for_each(Rect::new(213, 371, 57, 40), |x, y, run, value| {
            for x in x..x + run {
                assert_eq!(whole[&(x, y)], value, "({x}, {y})");
            }
        });
    }

    /// 四个角附近每个像素的浓度。
    fn collect(field: &ShadowField) -> Vec<(i32, i32, f32)> {
        let mut values = Vec::new();
        for corner in [Rect::new(40, 40, 120, 120), Rect::new(640, 450, 120, 120)] {
            field.for_each(corner, |x, y, run, value| {
                values.extend((x..x + run).map(|x| (x, y, value)));
            });
        }
        values
    }

    #[test]
    fn shadow_bounds_cover_everything_drawn() {
        let mut canvas = Canvas::new(120, 120);
        let shape = Rect::new(40, 40, 40, 40);
        canvas
            .painter(canvas.bounds())
            .draw_shadow(shape, 3, 8.0, 5.0, Color::hex(0x000000));
        let bounds = shadow_bounds(shape.translate(0, 3), 5.0);
        for y in 0..120 {
            for x in 0..120 {
                if alpha_at(&canvas, x, y) > 0 {
                    assert!(bounds.contains(f64::from(x), f64::from(y)), "({x}, {y})");
                }
            }
        }
    }
}
