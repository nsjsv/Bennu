//! 圆角矩形的柔和阴影：直接算「圆角矩形做高斯模糊」在每个像素上的值，不真的去模糊。
//!
//! 公式沿 y 方向对高斯核取 4 个样本，每个样本在 x 方向用误差函数求圆角矩形那一行的积分。
//! 离四个角足够远的地方，阴影只和到那条边的距离有关，按行、按列各算一次复用，
//! 逐像素的完整计算只落在四个角附近。

use crate::{Color, Painter, Rect};

/// 高斯核在 3σ 以外的贡献可以忽略。
const REACH_IN_SIGMAS: f32 = 3.0;

impl Painter<'_> {
    /// 画 `shape` 的阴影，只画在形状外面那一圈：形状里面会被调用方随后画的不透明形状盖住，
    /// 不必算。
    pub fn draw_shadow(&mut self, shape: Rect, radius: f32, sigma: f32, color: Color) {
        if sigma <= 0.0 || color.a <= 0.0 {
            return;
        }
        let field = ShadowField::new(shape, radius, sigma);
        let area = field.bounds().intersect(self.clip());
        field.for_each(area, |x, y, value| {
            if value > 0.002 {
                self.blend_pixel(x, y, color.premultiplied(value));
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
    /// 形状里面这块会被形状本身盖住，不算。
    hidden: Rect,
    profile: ShadowProfile,
}

impl ShadowField {
    pub(crate) fn new(shape: Rect, radius: f32, sigma: f32) -> Self {
        let half = (shape.width as f32 / 2.0, shape.height as f32 / 2.0);
        let corner = radius.min(half.0).min(half.1).max(0.0);
        Self {
            shape,
            center: (shape.x as f32 + half.0, shape.y as f32 + half.1),
            half,
            corner_zone: corner + sigma * REACH_IN_SIGMAS,
            hidden: shape.inset(corner.ceil() as i32),
            profile: ShadowProfile {
                half,
                corner,
                sigma,
            },
        }
    }

    /// 阴影会盖到的范围。
    pub(crate) fn bounds(&self) -> Rect {
        shadow_bounds(self.shape, self.profile.sigma)
    }

    /// 对 `area` 里每个要算的像素调用 `visit(x, y, 浓度)`（形状里面会被盖住的那块跳过）。
    pub(crate) fn for_each(&self, area: Rect, mut visit: impl FnMut(i32, i32, f32)) {
        let mut column_values = vec![f32::NAN; area.width.max(0) as usize];
        for y in area.y..area.bottom() {
            let local_y = y as f32 + 0.5 - self.center.1;
            let mut row_value = f32::NAN;
            // 穿过形状里面的行只走两头：卡片里一块小区域重画时，不用逐个像素问「在不在里面」。
            let (skip_from, skip_to) = if (self.hidden.y..self.hidden.bottom()).contains(&y) {
                (self.hidden.x, self.hidden.right())
            } else {
                (area.right(), area.right())
            };
            let columns =
                (area.x..area.right().min(skip_from)).chain(skip_to.max(area.x)..area.right());
            for x in columns {
                let local_x = x as f32 + 0.5 - self.center.0;
                let value = if local_x.abs() <= self.half.0 - self.corner_zone {
                    if row_value.is_nan() {
                        row_value = self.profile.value(0.0, local_y);
                    }
                    row_value
                } else if local_y.abs() <= self.half.1 - self.corner_zone {
                    let cached = &mut column_values[(x - area.x) as usize];
                    if cached.is_nan() {
                        *cached = self.profile.value(local_x, 0.0);
                    }
                    *cached
                } else {
                    self.profile.value(local_x, local_y)
                };
                visit(x, y, value);
            }
        }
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
            .draw_shadow(shape, 12.0, 6.0, Color::hex(0x000000));
        let near = alpha_at(&canvas, 100, 92);
        let far = alpha_at(&canvas, 100, 104);
        assert!(near > far && far > 0, "离边越远越淡：{near} → {far}");
        // 直边上按行复用的值和逐像素算的一致：同一行、不同 x 处相同。
        assert_eq!(alpha_at(&canvas, 80, 92), alpha_at(&canvas, 120, 92));
        assert_eq!(alpha_at(&canvas, 100, 60), 0, "形状里面不画");
    }

    #[test]
    fn shadow_bounds_cover_everything_drawn() {
        let mut canvas = Canvas::new(120, 120);
        let shape = Rect::new(40, 40, 40, 40);
        canvas
            .painter(canvas.bounds())
            .draw_shadow(shape, 8.0, 5.0, Color::hex(0x000000));
        let bounds = shadow_bounds(shape, 5.0);
        for y in 0..120 {
            for x in 0..120 {
                if alpha_at(&canvas, x, y) > 0 {
                    assert!(bounds.contains(f64::from(x), f64::from(y)), "({x}, {y})");
                }
            }
        }
    }
}
