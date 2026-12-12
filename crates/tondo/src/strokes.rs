//! 线条和圆：线条图标、对勾、滑块的圆钮。都按像素中心到形状的距离算覆盖率。

use crate::{Color, Painter, Rect};

impl Painter<'_> {
    /// 一条折线，两端和拐角都是圆的。整条线按「到最近一段的距离」一次算完，拐角处不会因为
    /// 两段各画一次而叠出一个深点。
    pub fn draw_polyline(&mut self, points: &[(f32, f32)], width: f32, color: Color) {
        if points.len() < 2 || width <= 0.0 || color.a <= 0.0 {
            return;
        }
        let half = width / 2.0;
        let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in points {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
        let bounds = Rect::from_edges(
            (left - half - 1.0).floor() as i32,
            (top - half - 1.0).floor() as i32,
            (right + half + 1.0).ceil() as i32,
            (bottom + half + 1.0).ceil() as i32,
        );
        let area = bounds.intersect(self.clip());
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

    fn circle(&mut self, center: (f32, f32), outer: f32, inner: Option<f32>, color: Color) {
        if outer <= 0.0 || color.a <= 0.0 {
            return;
        }
        let bounds = Rect::from_edges(
            (center.0 - outer - 1.0).floor() as i32,
            (center.1 - outer - 1.0).floor() as i32,
            (center.0 + outer + 1.0).ceil() as i32,
            (center.1 + outer + 1.0).ceil() as i32,
        );
        let area = bounds.intersect(self.clip());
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
