//! 点开、收起时转的小箭头：列表里展开的一行、点开菜单的按钮画的是同一个。

use tondo::{Color, Painter};

/// 正中在 `center`、边长 `side`（物理像素）的一个箭头：朝右的转 `degrees` 度，90 度朝下。
pub(crate) fn draw_arrow(
    painter: &mut Painter,
    center: (f32, f32),
    side: f32,
    degrees: f32,
    color: Color,
) {
    let unit = side / 24.0;
    let (sin, cos) = degrees.to_radians().sin_cos();
    let points = [(9.5, 6.0), (15.5, 12.0), (9.5, 18.0)].map(|(x, y): (f32, f32)| {
        let (x, y) = ((x - 12.0) * unit, (y - 12.0) * unit);
        (center.0 + x * cos - y * sin, center.1 + x * sin + y * cos)
    });
    painter.draw_polyline(&points, 1.85 * unit, color);
}
