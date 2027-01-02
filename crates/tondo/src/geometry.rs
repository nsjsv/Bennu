/// 物理像素上的矩形。所有绘制和重画区域都落在整像素上：线和边缘对齐像素才不发虚，
/// 区域也才能直接拿去挪像素、交给合成器。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// 由左上、右下两个角构造；右下在左上之前时得到空矩形。
    pub fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self::new(left, top, (right - left).max(0), (bottom - top).max(0))
    }

    pub const fn right(&self) -> i32 {
        self.x + self.width
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub const fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub fn area(&self) -> i64 {
        if self.is_empty() {
            0
        } else {
            i64::from(self.width) * i64::from(self.height)
        }
    }

    pub fn intersect(&self, other: Rect) -> Rect {
        Rect::from_edges(
            self.x.max(other.x),
            self.y.max(other.y),
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        )
    }

    pub fn intersects(&self, other: Rect) -> bool {
        !self.intersect(other).is_empty()
    }

    /// 绕中心顺时针转 `turn`（弧度）以后盖到的整像素框，四周再多一像素：转过的蒙版按双线性取，最外一圈
    /// 会渗出去一点。
    pub fn turned(&self, turn: f32) -> Rect {
        let (sin, cos) = turn.sin_cos();
        let (width, height) = (self.width as f32, self.height as f32);
        let half_width = (cos.abs() * width + sin.abs() * height) / 2.0;
        let half_height = (sin.abs() * width + cos.abs() * height) / 2.0;
        let center = (self.x as f32 + width / 2.0, self.y as f32 + height / 2.0);
        Rect::from_edges(
            (center.0 - half_width).floor() as i32 - 1,
            (center.1 - half_height).floor() as i32 - 1,
            (center.0 + half_width).ceil() as i32 + 1,
            (center.1 + half_height).ceil() as i32 + 1,
        )
    }

    /// 能同时盖住两个矩形的最小矩形；空矩形不参与。
    pub fn union(&self, other: Rect) -> Rect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return *self;
        }
        Rect::from_edges(
            self.x.min(other.x),
            self.y.min(other.y),
            self.right().max(other.right()),
            self.bottom().max(other.bottom()),
        )
    }

    /// 去掉和 `other` 重叠的部分剩下的，互不重叠的至多四块：上、下两整条，中间左、右两段。
    pub fn minus(&self, other: Rect) -> impl Iterator<Item = Rect> {
        let cut = self.intersect(other);
        let pieces = if cut.is_empty() {
            [*self, Rect::default(), Rect::default(), Rect::default()]
        } else {
            [
                Rect::from_edges(self.x, self.y, self.right(), cut.y),
                Rect::from_edges(self.x, cut.bottom(), self.right(), self.bottom()),
                Rect::from_edges(self.x, cut.y, cut.x, cut.bottom()),
                Rect::from_edges(cut.right(), cut.y, self.right(), cut.bottom()),
            ]
        };
        pieces.into_iter().filter(|piece| !piece.is_empty())
    }

    pub fn contains_rect(&self, other: Rect) -> bool {
        other.is_empty()
            || (other.x >= self.x
                && other.y >= self.y
                && other.right() <= self.right()
                && other.bottom() <= self.bottom())
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x)
            && y >= f64::from(self.y)
            && x < f64::from(self.right())
            && y < f64::from(self.bottom())
    }

    /// 四边各收进 `amount` 像素（负数是向外扩）。
    pub fn inset(&self, amount: i32) -> Rect {
        Rect::from_edges(
            self.x + amount,
            self.y + amount,
            self.right() - amount,
            self.bottom() - amount,
        )
    }

    /// 跟着 `shift` 挪过去。
    pub fn shifted(self, shift: Shift) -> Rect {
        let (dx, dy) = shift.offset();
        self.translate(dx, dy)
    }

    pub fn translate(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.width, self.height)
    }
}

/// 横还是竖。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// 沿着一个方向整体挪了多少（物理像素，正数往右、往下）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    pub axis: Axis,
    pub by: i32,
}

impl Shift {
    /// 横着挪多少、竖着挪多少。
    pub fn offset(self) -> (i32, i32) {
        match self.axis {
            Axis::Horizontal => (self.by, 0),
            Axis::Vertical => (0, self.by),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Rect;

    #[test]
    fn union_ignores_empty_rects() {
        let rect = Rect::new(2, 3, 4, 5);
        assert_eq!(Rect::default().union(rect), rect);
        assert_eq!(rect.union(Rect::new(9, 9, 0, 4)), rect);
    }

    #[test]
    fn disjoint_rects_intersect_to_empty() {
        let left = Rect::new(0, 0, 10, 10);
        let right = Rect::new(10, 0, 10, 10);
        assert!(left.intersect(right).is_empty());
        assert!(!left.intersects(right));
    }
}
