//! 线条和圆：线条图标、对勾、滑块的圆钮。都按像素中心到形状的距离算覆盖率。

use crate::raster::Raster;
use crate::scene::Command;
use crate::{Color, Painter, Rect};

impl Painter<'_> {
    /// 一条折线，两端和拐角都是圆的。整条线按「到最近一段的距离」一次算完，拐角处不会因为
    /// 两段各画一次而叠出一个深点。
    pub fn draw_polyline(&mut self, points: &[(f32, f32)], width: f32, color: Color) {
        if points.len() < 2 || width <= 0.0 || color.a <= 0.0 {
            return;
        }
        self.record(
            polyline_bounds(points, width),
            Command::Polyline {
                points: points.into(),
                width,
                color,
            },
        );
    }

    pub fn fill_circle(&mut self, center: (f32, f32), radius: f32, color: Color) {
        self.circle(center, radius, None, color);
    }

    /// 圆环，`width` 宽的线沿着半径 `radius` 的圆走（线的中心在圆上）。
    pub fn stroke_circle(&mut self, center: (f32, f32), radius: f32, width: f32, color: Color) {
        self.circle(
            center,
            radius + width / 2.0,
            Some(radius - width / 2.0),
            color,
        );
    }

    /// 一段圆弧，`width` 宽的线沿着半径 `radius` 的圆走，两头是圆的：从 `start`（弧度，0 朝右，
    /// 屏幕上 y 朝下，所以正的是顺时针）转过 `sweep`。环形进度、转圈用。
    pub fn stroke_arc(
        &mut self,
        center: (f32, f32),
        radius: f32,
        width: f32,
        (start, sweep): (f32, f32),
        color: Color,
    ) {
        if sweep >= std::f32::consts::TAU {
            return self.stroke_circle(center, radius, width, color);
        }
        if sweep <= 0.0 || width <= 0.0 || color.a <= 0.0 {
            return;
        }
        self.record(
            circle_bounds(center, radius + width / 2.0),
            Command::Arc {
                center,
                radius,
                width,
                angles: (start, sweep),
                color,
            },
        );
    }

    fn circle(&mut self, center: (f32, f32), outer: f32, inner: Option<f32>, color: Color) {
        if outer <= 0.0 || color.a <= 0.0 {
            return;
        }
        self.record(
            circle_bounds(center, outer),
            Command::Circle {
                center,
                outer,
                inner,
                color,
            },
        );
    }
}

impl Raster<'_> {
    pub(crate) fn draw_polyline(&mut self, points: &[(f32, f32)], width: f32, color: Color) {
        let half = width / 2.0;
        let area = polyline_bounds(points, width).intersect(self.clip);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let point = (x as f32 + 0.5, y as f32 + 0.5);
                let distance = points
                    .windows(2)
                    .map(|segment| distance_to_segment(point, segment[0], segment[1]))
                    .fold(f32::MAX, f32::min);
                let coverage = (half + 0.5 - distance).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    self.blend_pixel(x, y, color.premultiplied(coverage));
                }
            }
        }
    }

    pub(crate) fn stroke_arc(
        &mut self,
        center: (f32, f32),
        radius: f32,
        width: f32,
        (start, sweep): (f32, f32),
        color: Color,
    ) {
        use std::f32::consts::TAU;
        let half = width / 2.0;
        let ends = [start, start + sweep].map(|angle| {
            (
                center.0 + radius * angle.cos(),
                center.1 + radius * angle.sin(),
            )
        });
        let area = circle_bounds(center, radius + half).intersect(self.clip);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let (dx, dy) = (px - center.0, py - center.1);
                let along = (dy.atan2(dx) - start).rem_euclid(TAU);
                let distance = if along <= sweep {
                    ((dx * dx + dy * dy).sqrt() - radius).abs()
                } else {
                    ends.iter()
                        .map(|end| ((px - end.0).powi(2) + (py - end.1).powi(2)).sqrt())
                        .fold(f32::MAX, f32::min)
                };
                let coverage = (half + 0.5 - distance).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    self.blend_pixel(x, y, color.premultiplied(coverage));
                }
            }
        }
    }

    /// 半径 `outer` 的圆盘，有 `inner` 时挖掉里面那么大的一块（圆环）。
    pub(crate) fn circle(
        &mut self,
        center: (f32, f32),
        outer: f32,
        inner: Option<f32>,
        color: Color,
    ) {
        let area = circle_bounds(center, outer).intersect(self.clip);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let dx = x as f32 + 0.5 - center.0;
                let dy = y as f32 + 0.5 - center.1;
                let distance = (dx * dx + dy * dy).sqrt();
                let mut coverage = (outer + 0.5 - distance).clamp(0.0, 1.0);
                if let Some(inner) = inner {
                    coverage *= (distance - inner + 0.5).clamp(0.0, 1.0);
                }
                if coverage > 0.0 {
                    self.blend_pixel(x, y, color.premultiplied(coverage));
                }
            }
        }
    }
}

/// 折线（`width` 宽、两头圆）会碰到的整像素范围。
fn polyline_bounds(points: &[(f32, f32)], width: f32) -> Rect {
    let half = width / 2.0;
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in points {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
    }
    Rect::from_edges(
        (left - half - 1.0).floor() as i32,
        (top - half - 1.0).floor() as i32,
        (right + half + 1.0).ceil() as i32,
        (bottom + half + 1.0).ceil() as i32,
    )
}

/// 半径 `outer` 的圆会碰到的整像素范围。
fn circle_bounds(center: (f32, f32), outer: f32) -> Rect {
    Rect::from_edges(
        (center.0 - outer - 1.0).floor() as i32,
        (center.1 - outer - 1.0).floor() as i32,
        (center.0 + outer + 1.0).ceil() as i32,
        (center.1 + outer + 1.0).ceil() as i32,
    )
}

fn distance_to_segment(point: (f32, f32), start: (f32, f32), end: (f32, f32)) -> f32 {
    let (vx, vy) = (end.0 - start.0, end.1 - start.1);
    let (wx, wy) = (point.0 - start.0, point.1 - start.1);
    let length = vx * vx + vy * vy;
    let t = if length > 0.0 {
        ((wx * vx + wy * vy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (px, py) = (start.0 + vx * t - point.0, start.1 + vy * t - point.1);
    (px * px + py * py).sqrt()
}

#[cfg(test)]
mod tests {
    use crate::{Canvas, Color};

    fn alpha(canvas: &Canvas, x: u32, y: u32) -> u8 {
        canvas.pixels()[((y * canvas.width() + x) * 4 + 3) as usize]
    }

    #[test]
    fn an_arc_covers_only_its_sweep_with_round_ends() {
        use std::f32::consts::{FRAC_PI_2, PI};
        let mut canvas = Canvas::new(60, 60);
        // 从正上方顺时针转到正右方：右上那四分之一。
        canvas.painter(canvas.bounds()).stroke_arc(
            (30.0, 30.0),
            20.0,
            4.0,
            (-FRAC_PI_2, FRAC_PI_2),
            Color::hex(0xffffff),
        );
        let on_arc = (
            30.0 + 20.0 * (PI / 4.0).cos(),
            30.0 - 20.0 * (PI / 4.0).sin(),
        );
        assert_eq!(alpha(&canvas, on_arc.0 as u32, on_arc.1 as u32), 255);
        assert_eq!(alpha(&canvas, 15, 45), 0, "左下不画");
        assert_eq!(alpha(&canvas, 50, 45), 0, "右下不画");
        // 正上方那一头是圆帽：往左超出一点（半个线宽以内）还有，再远没有。
        assert!(alpha(&canvas, 28, 10) > 0);
        assert_eq!(alpha(&canvas, 24, 10), 0);
    }

    #[test]
    fn polyline_corner_is_not_darker_than_its_segments() {
        let mut canvas = Canvas::new(40, 40);
        let color = Color::hex(0xffffff).with_alpha(0.5);
        canvas.painter(canvas.bounds()).draw_polyline(
            &[(5.0, 20.5), (20.0, 20.5), (20.0, 35.0)],
            3.0,
            color,
        );
        assert_eq!(
            alpha(&canvas, 20, 20),
            alpha(&canvas, 12, 20),
            "拐角和线上一样深"
        );
        assert_eq!(alpha(&canvas, 12, 30), 0);
    }

    #[test]
    fn ring_leaves_its_middle_empty() {
        let mut canvas = Canvas::new(40, 40);
        canvas.painter(canvas.bounds()).stroke_circle(
            (20.0, 20.0),
            10.0,
            2.0,
            Color::hex(0xffffff),
        );
        assert_eq!(alpha(&canvas, 20, 20), 0);
        assert_eq!(alpha(&canvas, 29, 20), 255);
    }
}
