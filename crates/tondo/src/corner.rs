//! 圆角的形状：连续曲率的圆角。
//!
//! 圆弧接直边，接缝处的弯曲程度从 0 一下跳到 1/半径，眼睛看得出那里「折」了一下。这里的角用
//! 超椭圆 |x/a|ⁿ + |y/a|ⁿ = 1（n > 2 时在接缝处弯曲程度为 0），弯曲从直边上慢慢加上去。
//! a、n 按「对角线上往里凹的深度和半径 r 的圆角相同」来取，看上去和同样半径的圆角一样大，
//! 只是更顺；形状放不下（胶囊、开关这类两头是半圆的）时 a 收到半边长，n 跟着回到 2，就是正圆。

use crate::Rect;

/// 曲线从离角多少倍半径处开始弯。再短接缝又看得出来，再长直边显得被削短了。
const SMOOTHING: f32 = 1.6;

/// 半径 r 的圆角，对角线上离外角的距离是 r·(1 − 1/√2)（每个方向上）。
const CIRCLE_DIAGONAL_INSET: f32 = 1.0 - std::f32::consts::FRAC_1_SQRT_2;

/// 一种角的覆盖率表（见 [`RoundedShape::corner_mask`]）。
pub(crate) struct CornerMask {
    pub(crate) size: i32,
    pub(crate) coverage: Box<[u8]>,
    /// 每行从第几列起覆盖率一直是满的：角里只有这之前的几个像素要逐个按覆盖率混，后面并进中间那段整段
    /// 填（大圆角的角能占整块的大半，逐个算慢好几倍）。
    pub(crate) solid_from: Box<[i32]>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RoundedShape {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    /// 角从离外角多远开始弯。
    extent: f32,
    exponent: f32,
}

impl RoundedShape {
    /// `rect` 四边各收进 `inset`、圆角半径 `radius` 的形状。
    pub(crate) fn new(rect: Rect, radius: f32, inset: f32) -> Self {
        Self::from_edges(
            rect.x as f32 + inset,
            rect.y as f32 + inset,
            rect.right() as f32 - inset,
            rect.bottom() as f32 - inset,
            radius,
        )
    }

    /// `rect` 绕中心横向、纵向各缩放 `scale` 倍（半径按小的那个缩）。边缘落在小数像素上。
    pub(crate) fn scaled(rect: Rect, radius: f32, (scale_x, scale_y): (f32, f32)) -> Self {
        let center_x = rect.x as f32 + rect.width as f32 / 2.0;
        let center_y = rect.y as f32 + rect.height as f32 / 2.0;
        let half_width = rect.width as f32 / 2.0 * scale_x;
        let half_height = rect.height as f32 / 2.0 * scale_y;
        Self::from_edges(
            center_x - half_width,
            center_y - half_height,
            center_x + half_width,
            center_y + half_height,
            radius * scale_x.min(scale_y),
        )
    }

    /// 四边各往里收 `by`、圆角半径换成 `radius` 的形状（描边的内框）。
    pub(crate) fn inset(&self, by: f32, radius: f32) -> Self {
        Self::from_edges(
            self.left + by,
            self.top + by,
            self.right - by,
            self.bottom - by,
            radius,
        )
    }

    pub(crate) fn from_edges(left: f32, top: f32, right: f32, bottom: f32, radius: f32) -> Self {
        let half = ((right - left) / 2.0).min((bottom - top) / 2.0).max(0.0);
        let radius = radius.clamp(0.0, half);
        let extent = (radius * SMOOTHING).min(half);
        let exponent = if radius <= 0.0 || extent <= radius {
            2.0
        } else {
            // a·(1 − 2^(−1/n)) = r·(1 − 1/√2)，解出 n。
            -1.0 / (1.0 - CIRCLE_DIAGONAL_INSET * radius / extent).log2()
        };
        Self {
            left,
            top,
            right,
            bottom,
            extent,
            exponent,
        }
    }

    /// 给别的画法看的样子。
    pub(crate) fn view(&self) -> crate::Shape {
        crate::Shape {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
            extent: self.extent,
            exponent: self.exponent,
        }
    }

    /// 同一种角（弯曲范围、指数都一样）在哪个整像素对齐的矩形上覆盖率都一样。
    pub(crate) fn corner_key(&self) -> (u32, u32) {
        (self.extent.to_bits(), self.exponent.to_bits())
    }

    /// 这种角的覆盖率表：左上角 `size`×`size` 那一块，按行存；另外三个角是它的镜像。
    pub(crate) fn corner_mask(&self) -> CornerMask {
        let size = self.extent.ceil() as i32;
        // 足够大，别的角碰不到左上角那一块。
        let span = (2 * size + 2) as f32;
        let reference = RoundedShape {
            left: 0.0,
            top: 0.0,
            right: span,
            bottom: span,
            ..*self
        };
        // 和画的时候一样按行：碰不到的、盖满的两段直接定，只有跨着曲线的像素逐个算（大圆角的表有上万个像素）。
        let level = |coverage: f32| (coverage * 255.0 + 0.5) as u8;
        let coverage: Box<[u8]> = (0..size)
            .flat_map(|y| {
                let reach = reference.row_reach(y).map_or(size, |(start, _)| start);
                let (solid, _, row) = reference.row_interior(y);
                (0..size).map(move |x| match x {
                    x if x < reach => 0,
                    x if x >= solid => level(row),
                    x => level(reference.coverage(x, y)),
                })
            })
            .collect();
        let solid_from = coverage
            .chunks(size.max(1) as usize)
            .map(|row| {
                let partial = row.iter().rposition(|cover| *cover < 255);
                partial.map_or(0, |last| last as i32 + 1)
            })
            .collect();
        CornerMask {
            size,
            coverage,
            solid_from,
        }
    }

    /// 盖住形状的整像素范围。
    pub(crate) fn pixel_bounds(&self) -> Rect {
        Rect::from_edges(
            self.left.floor() as i32,
            self.top.floor() as i32,
            self.right.ceil() as i32,
            self.bottom.ceil() as i32,
        )
    }

    /// 第 `y` 行里，覆盖率只取决于这一行（离左右边都超过半个像素，在角里的落在角的曲线里面半个像素以上）的像素范围
    /// `[start, end)`，以及这些像素的覆盖率。角里的那段按这一行和曲线的交点算，不逐个像素算：大圆角的角上
    /// 大半是盖满的。
    pub(crate) fn row_interior(&self, y: i32) -> (i32, i32, f32) {
        let center_y = y as f32 + 0.5;
        // 在角里的行：盖满的部分到曲线里面半个像素为止（那里范数离边至少半个像素，覆盖率是 1）。
        let reach = self
            .corner_depth(center_y)
            .map(|dy| self.corner_reach(dy, self.extent - 0.5).unwrap_or(0.0));
        let (inner_left, inner_right) = match reach {
            Some(reach) => (
                (self.left + self.extent - reach).max(self.left + 0.5),
                (self.right - self.extent + reach).min(self.right - 0.5),
            ),
            None => (self.left + 0.5, self.right - 0.5),
        };
        let start = (inner_left - 0.5).ceil() as i32;
        let end = ((inner_right - 0.5).floor() as i32 + 1).max(start);
        let vertical = (self.top - center_y).max(center_y - self.bottom);
        (start, end, (0.5 - vertical).clamp(0.0, 1.0))
    }

    /// 中心在 `center_y` 的这一行在角里时离角心竖着多远（大于 0）；不在角里是 `None`。
    fn corner_depth(&self, center_y: f32) -> Option<f32> {
        let dy = (self.top + self.extent - center_y).max(center_y - (self.bottom - self.extent));
        (dy > 0.0).then_some(dy)
    }

    /// 角里离角心竖着 `dy` 的这一行上，范数等于 `level` 的点横着离角心多远；这一行碰不到那条线是 `None`。
    fn corner_reach(&self, dy: f32, level: f32) -> Option<f32> {
        if level <= 0.0 || dy >= level {
            return None;
        }
        let n = self.exponent;
        Some(match n == 2.0 {
            true => (level * level - dy * dy).sqrt(),
            false => (level.powf(n) - dy.powf(n)).powf(1.0 / n),
        })
    }

    /// 第 `y` 行里覆盖率可能不是 0 的像素范围 `[start, end)`：外面的像素中心离边至少半个像素（角里离曲线外面半个
    /// 像素以上，范数比角大半个像素：覆盖率是 0）。这一行碰不到形状是 `None`。
    pub(crate) fn row_reach(&self, y: i32) -> Option<(i32, i32)> {
        let center_y = y as f32 + 0.5;
        let empty = self.right <= self.left || self.bottom <= self.top;
        let outside = center_y <= self.top - 0.5 || center_y >= self.bottom + 0.5;
        if empty || outside {
            return None;
        }
        let (mut left, mut right) = (self.left - 0.5, self.right + 0.5);
        if let Some(reach) = self
            .corner_depth(center_y)
            .and_then(|dy| self.corner_reach(dy, self.extent + 0.5))
        {
            left = left.max(self.left + self.extent - reach - 0.5);
            right = right.min(self.right - self.extent + reach + 0.5);
        }
        Some((
            left.floor() as i32,
            (right.ceil() as i32).max(left.floor() as i32),
        ))
    }

    /// 像素 `(x, y)` 被形状盖住多少（0..=1），按像素中心到边界的距离算。
    pub(crate) fn coverage(&self, x: i32, y: i32) -> f32 {
        if self.right <= self.left || self.bottom <= self.top {
            return 0.0;
        }
        let center_x = x as f32 + 0.5;
        let center_y = y as f32 + 0.5;
        let dx = (self.left + self.extent - center_x)
            .max(center_x - (self.right - self.extent))
            .max(0.0);
        let dy = (self.top + self.extent - center_y)
            .max(center_y - (self.bottom - self.extent))
            .max(0.0);
        let outside = if dx > 0.0 && dy > 0.0 {
            self.corner_distance(dx, dy)
        } else {
            let horizontal = (self.left - center_x).max(center_x - self.right);
            let vertical = (self.top - center_y).max(center_y - self.bottom);
            horizontal.max(vertical)
        };
        (0.5 - outside).clamp(0.0, 1.0)
    }

    /// 角里一点（离角心 `dx`、`dy`，都大于 0）到角的边界的有向距离，近似到像素。
    fn corner_distance(&self, dx: f32, dy: f32) -> f32 {
        let n = self.exponent;
        if n == 2.0 {
            return (dx * dx + dy * dy).sqrt() - self.extent;
        }
        let norm = (dx.powf(n) + dy.powf(n)).powf(1.0 / n);
        // 范数的梯度长度：把「范数差」换算成像素距离，抗锯齿的过渡带才处处一样宽。
        let gradient =
            (dx.powf(2.0 * n - 2.0) + dy.powf(2.0 * n - 2.0)).sqrt() / norm.powf(n - 1.0);
        (norm - self.extent) / gradient
    }
}

/// 半径 `radius` 的圆角矩形里盖得满满的像素，用一叠矩形拼出来：第几行起让开几列，上下左右对称。告诉合成器哪里要
/// 模糊、哪里不透明时用，圆角外面一点都不沾。
pub fn rounded_region(rect: Rect, radius: f32) -> Vec<Rect> {
    let shape = RoundedShape::new(rect, radius, 0.0);
    let mut nested: Vec<Rect> = Vec::new();
    for row in 0..=shape.extent.ceil() as i32 {
        let (start, end, _) = shape.row_interior(rect.y + row);
        let part = Rect::from_edges(start, rect.y + row, end, rect.bottom() - row);
        let wider = nested.last().is_none_or(|outer| part.width > outer.width);
        if wider && !part.is_empty() {
            nested.push(part);
        }
    }
    nested
}

#[cfg(test)]
mod tests {
    use super::{rounded_region, RoundedShape, CIRCLE_DIAGONAL_INSET};
    use crate::Rect;

    #[test]
    fn capsules_keep_true_semicircles() {
        let pill = RoundedShape::new(Rect::new(0, 0, 120, 40), 20.0, 0.0);
        assert_eq!(pill.exponent, 2.0);
        assert_eq!(pill.extent, 20.0);
    }

    #[test]
    fn smooth_corner_dips_as_deep_as_a_circular_one() {
        let card = RoundedShape::new(Rect::new(0, 0, 400, 300), 20.0, 0.0);
        assert!(card.exponent > 2.0);
        let dip = card.extent * (1.0 - 2f32.powf(-1.0 / card.exponent));
        assert!((dip - 20.0 * CIRCLE_DIAGONAL_INSET).abs() < 1e-3, "{dip}");
    }

    /// 拼出来的正好是盖满的那些像素：少了角上有一块没糊，多了糊到圆角外面。
    #[test]
    fn the_region_is_every_pixel_the_rounded_rect_covers_whole() {
        let sizes = [
            (400, 300, 20.0),
            (220, 90, 12.0),
            (180, 40, 20.0),
            (90, 60, 0.0),
        ];
        for (width, height, radius) in sizes {
            let rect = Rect::new(7, 11, width, height);
            let shape = RoundedShape::new(rect, radius, 0.0);
            let region = rounded_region(rect, radius);
            for y in 0..height + 22 {
                for x in 0..width + 14 {
                    let pixel = Rect::new(x, y, 1, 1);
                    let inside = region.iter().any(|part| part.intersects(pixel));
                    let covered = shape.coverage(x, y);
                    let right = if inside {
                        covered > 0.99
                    } else {
                        covered < 1.0
                    };
                    assert!(right, "圆角 {radius} 的 ({x}, {y})：{inside} {covered}");
                }
            }
        }
    }

    #[test]
    fn corner_meets_the_straight_edge_without_a_step() {
        // 刚进入角区的那一列，覆盖率和直边上一样；沿着边往角走，覆盖率不会突然变。
        let card = RoundedShape::new(Rect::new(0, 0, 400, 300), 24.0, 0.0);
        let mut previous = card.coverage(0, 150);
        for y in (0..150).rev() {
            let coverage = card.coverage(0, y);
            assert!(
                previous - coverage < 0.35,
                "y = {y}：{previous} → {coverage}"
            );
            previous = coverage;
        }
        assert_eq!(card.coverage(0, 0), 0.0);
    }
}
