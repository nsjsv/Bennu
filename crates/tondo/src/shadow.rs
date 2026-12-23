//! 圆角矩形的柔和阴影：直接算「圆角矩形做高斯模糊」在每个像素上的值，不真的去模糊。
//!
//! 公式沿 y 方向对高斯核取 4 个样本，每个样本在 x 方向用误差函数求圆角矩形那一行的积分。
//! 离四个角足够远的地方，阴影只和到那条边的距离有关，按行、按列各算一次复用，
//! 逐像素的完整计算只落在四个角附近。形状比阴影大时四个角查一张共用的表；形状小、阴影宽
//! （对话框这种）时角连成一片查不了表，这时一行里隔几个像素算一次、中间按直线补
//! （[`SmoothRows`]），上下对称的两行只算一次；同一个阴影再画时 CPU 画布把算好的整块存起来查
//! （[`ShadowShades`]）。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use rayon::prelude::*;

use crate::corner::RoundedShape;
use crate::raster::Raster;
use crate::scene::{Command, Step};
use crate::{Color, Painter, Rect};

/// 高斯核在 3σ 以外的贡献可以忽略。
const REACH_IN_SIGMAS: f32 = 3.0;
/// 存起来的整块阴影一次分给一个线程算多少行。
const SHADE_BAND_ROWS: usize = 16;
/// 存起来的整块阴影一共最多占这么多字节，再存就清空重来；一块比这还大的不存，每次照算。
const MAX_SHADE_BYTES: usize = 4 << 20;
/// 记着见过的阴影样子超过这么多种就清空重来（大小每帧在变的阴影，每帧一种）。
const MAX_SEEN_SHADES: usize = 1024;

/// 一个阴影的样子：形状多宽多高、圆角、σ、往下错开多少。和画在哪无关。
type ShadeKey = (i32, i32, u32, u32, i32);

impl Painter<'_> {
    /// 画 `caster` 往下错开 `drop` 像素的阴影，只画在 `caster` 外面：随后画上去的形状是半透明的，里面也透不出
    /// 自己的影子；一大块卡片也只算露在外面的那一圈。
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
    /// 投下阴影的形状：里面没有阴影，边上的像素被它盖住几成就少几成。
    caster: RoundedShape,
    profile: ShadowProfile,
    /// 四个角共用的浓度表（形状够大时才有）。
    corners: Option<Arc<CornerShade>>,
    /// 阴影的样子（[`ShadowShades`] 按它存）。
    key: ShadeKey,
    /// 算好存起来的整块浓度：形状不够大、角上查不了表，CPU 画布画之前挂上的（[`ShadowShades::prepare`]）。
    shade: OnceLock<Arc<ShadowShade>>,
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
            key: (
                caster.width,
                caster.height,
                radius.to_bits(),
                sigma.to_bits(),
                drop,
            ),
            shade: OnceLock::new(),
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
    /// 浓度相同（直边外面的整段一次给出），其余一个一个给。投影的形状里面那段跳过。
    pub(crate) fn for_each(&self, area: Rect, mut visit: impl FnMut(i32, i32, i32, f32)) {
        if let Some(shade) = self.shade.get() {
            return shade.for_each(self.bounds(), area, visit);
        }
        let mut column_values = vec![f32::NAN; area.width.max(0) as usize];
        let mut smooth = SmoothRows::new(self);
        // 离左右两边都超过角的范围（阴影的、投影子的）的那段：浓度只看这一行。
        let straight = self.half.0 - self.corner_zone.max(self.caster.view().extent);
        let straight_from = (self.center.0 - straight - 0.5).ceil() as i32;
        let straight_to = (self.center.0 + straight - 0.5).floor() as i32 + 1;
        for y in area.y..area.bottom() {
            let local_y = y as f32 + 0.5 - self.center.1;
            // 投影的形状整个盖住的那段跳过，只走两头；两头里它碰得到的只有圆角上那几个像素。
            let (skip_from, skip_to) = match self.caster.row_interior(y) {
                (start, end, coverage) if coverage >= 1.0 => (start, end),
                _ => (area.right(), area.right()),
            };
            let (touched_from, touched_to) = self.caster.row_reach(y).unwrap_or_default();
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
                    let bare = match (touched_from..touched_to).contains(&x) {
                        true => 1.0 - self.caster.coverage(x, y),
                        false => 1.0,
                    };
                    visit(x, y, 1, value * bare);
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

/// CPU 画布存着的整块阴影（[`ShadowShade`]），按阴影的样子。同一个样子第二次画时才算整块存起来：拖着的卡片、
/// 滑着的圆钮、淡入淡出的菜单每帧在别处重画同一个阴影，查表不再逐点积分（一块 32 像素见方的卡片拖着走，每帧
/// 从 0.9 毫秒降到 0.2 毫秒）；大小每帧在变的（打开时放大的对话框）每次都是新样子，照原来只算要重画的那块，
/// 不白算整块。显卡画布自己算阴影，不经过这里。
#[derive(Default)]
pub(crate) struct ShadowShades {
    shades: HashMap<ShadeKey, Arc<ShadowShade>>,
    bytes: usize,
    seen: HashSet<ShadeKey>,
}

impl ShadowShades {
    /// 画 `steps` 之前，给里面（连同淡入淡出的组里）角上查不了表的阴影挂上存着的整块。
    pub(crate) fn prepare(&mut self, steps: &[Step]) {
        for step in steps {
            match &step.command {
                Command::Shadow { field, .. } if field.corners.is_none() => self.attach(field),
                Command::Group { steps, .. } => self.prepare(steps),
                _ => {}
            }
        }
    }

    fn attach(&mut self, field: &ShadowField) {
        let shade = match self.shades.get(&field.key) {
            Some(shade) => Arc::clone(shade),
            None => {
                let bytes = ShadowShade::bytes_for(field.bounds());
                if bytes > MAX_SHADE_BYTES {
                    return;
                }
                if self.seen.len() >= MAX_SEEN_SHADES {
                    self.seen.clear();
                }
                if self.seen.insert(field.key) {
                    return;
                }
                if self.bytes + bytes > MAX_SHADE_BYTES {
                    self.shades.clear();
                    self.bytes = 0;
                }
                let shade = Arc::new(ShadowShade::new(field));
                self.bytes += bytes;
                self.shades.insert(field.key, Arc::clone(&shade));
                shade
            }
        };
        // 同一份步骤只准备一次，挂过的不会再挂。
        let _ = field.shade.set(shade);
    }
}

/// 角上查不了表的阴影整块的浓度，每个像素一档（0..=255），从阴影范围的左上角起一行行排。只和阴影的样子
/// 有关、和画在哪无关。
pub(crate) struct ShadowShade {
    width: i32,
    levels: Box<[u8]>,
}

impl ShadowShade {
    /// 逐点算一遍（分给画的那几个线程）。按阴影自己的范围算的，和直接画时同一个像素一模一样。
    pub(crate) fn new(field: &ShadowField) -> Self {
        let bounds = field.bounds();
        let width = bounds.width.max(0);
        let mut levels = vec![0; Self::bytes_for(bounds)].into_boxed_slice();
        let fill_band = |(band, levels): (usize, &mut [u8])| {
            let top = bounds.y + (band * SHADE_BAND_ROWS) as i32;
            let rows = levels.len() as i32 / width;
            field.for_each(Rect::new(bounds.x, top, width, rows), |x, y, run, value| {
                let start = ((y - top) * width + x - bounds.x) as usize;
                levels[start..start + run as usize].fill((value * 255.0 + 0.5) as u8);
            });
        };
        let band = (SHADE_BAND_ROWS * width as usize).max(1);
        match crate::scene::pool() {
            Some(pool) => {
                pool.install(|| levels.par_chunks_mut(band).enumerate().for_each(fill_band));
            }
            None => levels.chunks_mut(band).enumerate().for_each(fill_band),
        }
        Self { width, levels }
    }

    /// 范围是 `bounds` 的阴影存起来占多少字节。
    fn bytes_for(bounds: Rect) -> usize {
        (bounds.width.max(0) * bounds.height.max(0)) as usize
    }

    /// 和 [`ShadowField::for_each`] 一样给出 `area` 里的浓度：浓度一样的一段一次给出，0 的跳过。
    fn for_each(&self, bounds: Rect, area: Rect, mut visit: impl FnMut(i32, i32, i32, f32)) {
        let area = area.intersect(bounds);
        for y in area.y..area.bottom() {
            let start = ((y - bounds.y) * self.width) as usize;
            let row = &self.levels[start..start + self.width as usize];
            let level = |x: i32| row[(x - bounds.x) as usize];
            let mut x = area.x;
            while x < area.right() {
                let run = (x + 1..area.right())
                    .find(|next| level(*next) != level(x))
                    .unwrap_or(area.right())
                    - x;
                if level(x) > 0 {
                    visit(x, y, run, f32::from(level(x)) / 255.0);
                }
                x += run;
            }
        }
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

    /// 半透明的形状盖在自己的影子上：里面处处和没有影子时一样，圆角里也看不出影子。大的（角查表）、小的（逐点算、
    /// 第二次画查存着的）都是。
    #[test]
    fn a_see_through_shape_shows_none_of_its_own_shadow() {
        let veil = Color::rgba(1.0, 1.0, 1.0, 0.1);
        for (shape, drop, radius, sigma) in [
            (Rect::new(40, 30, 160, 120), 4, 16.0, 6.0),
            (Rect::new(40, 30, 148, 80), 2, 16.0, 6.0),
            (Rect::new(40, 30, 64, 64), 3, 32.0, 16.0),
            (Rect::new(40, 30, 160, 120), 0, 40.0, 1.0),
        ] {
            let mut shaded = Canvas::new(260, 200);
            let mut plain = Canvas::new(260, 200);
            for _ in 0..2 {
                for canvas in [&mut shaded, &mut plain] {
                    let bounds = canvas.bounds();
                    canvas.painter(bounds).clear(bounds, Color::hex(0x404040));
                }
                shaded.painter(shaded.bounds()).draw_shadow(
                    shape,
                    drop,
                    radius,
                    sigma,
                    Color::rgba(0.0, 0.0, 0.0, 0.5),
                );
                for canvas in [&mut shaded, &mut plain] {
                    let bounds = canvas.bounds();
                    canvas
                        .painter(bounds)
                        .fill_rounded_rect(shape, radius, veil);
                }
                let outline = RoundedShape::new(shape, radius, 0.0);
                for (x, y) in (0..200).flat_map(|y| (0..260).map(move |x| (x, y))) {
                    if outline.coverage(x, y) >= 1.0 {
                        let (x, y) = (x as u32, y as u32);
                        assert_eq!(
                            shaded.rgba_at(x, y),
                            plain.rgba_at(x, y),
                            "{shape:?} 里的 ({x}, {y})"
                        );
                    }
                }
            }
        }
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
                    .value(x as f32 + 0.5 - center.0, y as f32 + 0.5 - center.1)
                    * (1.0 - field.caster.coverage(x, y));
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

    #[test]
    fn a_stored_shade_gives_what_integrating_gives_wherever_it_is_drawn() {
        // 拖着的小卡片那样：形状小、阴影宽，查不了角上的表，整块存起来。
        let field = ShadowField::new(Rect::new(200, 200, 64, 64), 3, 9.0, 16.0);
        assert!(!field.corners_stand_alone());
        let integrated = levels(&field, field.bounds());
        let moved = ShadowField::new(Rect::new(517, 41, 64, 64), 3, 9.0, 16.0);
        let _ = moved.shade.set(Arc::new(ShadowShade::new(&field)));
        let stored = levels(&moved, moved.bounds());
        let shifted: std::collections::HashMap<(i32, i32), u8> = integrated
            .iter()
            .map(|((x, y), level)| ((x + 317, y - 159), *level))
            .collect();
        assert!(!stored.is_empty());
        assert_eq!(stored, shifted, "挪到别处查表和在原处逐点算一样");
        // 只重画一小块时给的和整块里那几个像素一样。
        let part = Rect::new(500, 30, 40, 50);
        let partial = levels(&moved, part);
        assert!(!partial.is_empty());
        for ((x, y), level) in &partial {
            assert!(part.contains(f64::from(*x), f64::from(*y)));
            assert_eq!(stored[&(*x, *y)], *level, "({x}, {y})");
        }
    }

    #[test]
    fn a_shadow_is_stored_only_once_it_is_drawn_a_second_time() {
        let mut shades = ShadowShades::default();
        let shadow =
            |x: i32, width: i32| ShadowField::new(Rect::new(x, 10, width, 64), 3, 9.0, 16.0);
        let first = shadow(10, 64);
        shades.attach(&first);
        assert!(first.shade.get().is_none(), "头一回照算，只算要重画的那块");
        let again = shadow(300, 64);
        shades.attach(&again);
        assert!(
            again.shade.get().is_some(),
            "同一个样子挪到别处再画，查存着的"
        );
        // 每帧大小在变的（打开时放大的对话框）：每次都是新样子，不存。
        let wider = shadow(300, 66);
        shades.attach(&wider);
        assert!(wider.shade.get().is_none());
    }

    /// `area` 里每个画了的像素的浓度档（0 的不算）。
    fn levels(field: &ShadowField, area: Rect) -> std::collections::HashMap<(i32, i32), u8> {
        let mut levels = std::collections::HashMap::new();
        field.for_each(area, |x, y, run, value| {
            let level = (value * 255.0 + 0.5) as u8;
            if level > 0 {
                levels.extend((x..x + run).map(|x| ((x, y), level)));
            }
        });
        levels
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
