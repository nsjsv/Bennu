//! 逻辑像素下的点、位移、大小、矩形、内边距。

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

/// 一个点。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point<T = f32> {
    pub x: T,
    pub y: T,
}

impl<T> Point<T> {
    pub const fn new(x: T, y: T) -> Self {
        Self { x, y }
    }
}

impl Point {
    pub const ORIGIN: Self = Self::new(0.0, 0.0);

    pub fn distance(self, to: Self) -> f32 {
        (self.x - to.x).hypot(self.y - to.y)
    }
}

impl Add<Vector> for Point {
    type Output = Self;
    fn add(self, vector: Vector) -> Self {
        Self::new(self.x + vector.x, self.y + vector.y)
    }
}

impl Sub<Vector> for Point {
    type Output = Self;
    fn sub(self, vector: Vector) -> Self {
        Self::new(self.x - vector.x, self.y - vector.y)
    }
}

impl Sub for Point {
    type Output = Vector;
    fn sub(self, other: Self) -> Vector {
        Vector::new(self.x - other.x, self.y - other.y)
    }
}

impl AddAssign<Vector> for Point {
    fn add_assign(&mut self, vector: Vector) {
        *self = *self + vector;
    }
}

impl From<[f32; 2]> for Point {
    fn from([x, y]: [f32; 2]) -> Self {
        Self::new(x, y)
    }
}

/// 一段位移（滚动多少、偏移多少）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector<T = f32> {
    pub x: T,
    pub y: T,
}

impl<T> Vector<T> {
    pub const fn new(x: T, y: T) -> Self {
        Self { x, y }
    }
}

impl Vector {
    pub const ZERO: Self = Self::new(0.0, 0.0);
}

impl Add for Vector {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Vector {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y)
    }
}

impl AddAssign for Vector {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl SubAssign for Vector {
    fn sub_assign(&mut self, other: Self) {
        *self = *self - other;
    }
}

impl Mul<f32> for Vector {
    type Output = Self;
    fn mul(self, scale: f32) -> Self {
        Self::new(self.x * scale, self.y * scale)
    }
}

impl Neg for Vector {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

/// 一个大小。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Size<T = f32> {
    pub width: T,
    pub height: T,
}

impl<T> Size<T> {
    pub const fn new(width: T, height: T) -> Self {
        Self { width, height }
    }
}

impl Size {
    pub const ZERO: Self = Self::new(0.0, 0.0);
    pub const INFINITY: Self = Self::new(f32::INFINITY, f32::INFINITY);

    /// 两边各加上 `other`。
    pub fn expand(self, other: impl Into<Self>) -> Self {
        let other = other.into();
        Self::new(self.width + other.width, self.height + other.height)
    }

    pub fn min(self, other: Self) -> Self {
        Self::new(self.width.min(other.width), self.height.min(other.height))
    }

    pub fn max(self, other: Self) -> Self {
        Self::new(self.width.max(other.width), self.height.max(other.height))
    }
}

impl From<(f32, f32)> for Size {
    fn from((width, height): (f32, f32)) -> Self {
        Self::new(width, height)
    }
}

impl From<[f32; 2]> for Size {
    fn from([width, height]: [f32; 2]) -> Self {
        Self::new(width, height)
    }
}

impl Mul<f32> for Size {
    type Output = Self;
    fn mul(self, scale: f32) -> Self {
        Self::new(self.width * scale, self.height * scale)
    }
}

impl Div<f32> for Size {
    type Output = Self;
    fn div(self, scale: f32) -> Self {
        Self::new(self.width / scale, self.height / scale)
    }
}

/// 一个矩形：左上角和大小。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rectangle<T = f32> {
    pub x: T,
    pub y: T,
    pub width: T,
    pub height: T,
}

impl Rectangle {
    pub fn new(top_left: Point, size: Size) -> Self {
        Self {
            x: top_left.x,
            y: top_left.y,
            width: size.width,
            height: size.height,
        }
    }

    /// 从原点起、这么大。
    pub fn with_size(size: Size) -> Self {
        Self::new(Point::ORIGIN, size)
    }

    pub fn position(&self) -> Point {
        Point::new(self.x, self.y)
    }

    pub fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }

    pub fn center(&self) -> Point {
        Point::new(self.center_x(), self.center_y())
    }

    pub fn center_x(&self) -> f32 {
        self.x + self.width / 2.0
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.height / 2.0
    }

    /// 点在里面（含左边、上边，不含右边、下边）。
    pub fn contains(&self, point: Point) -> bool {
        self.x <= point.x
            && point.x < self.x + self.width
            && self.y <= point.y
            && point.y < self.y + self.height
    }

    pub fn intersects(&self, other: &Self) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }

    /// 两个矩形重叠的那块；不重叠时 `None`。
    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        (left < right && top < bottom).then_some(Self {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }

    /// 刚好盖住两个矩形的那个。
    pub fn union(&self, other: &Self) -> Self {
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Self {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    }

    /// 四边往外扩 `padding`。
    pub fn expand(self, padding: impl Into<Padding>) -> Self {
        let padding = padding.into();
        Self {
            x: self.x - padding.left,
            y: self.y - padding.top,
            width: self.width + padding.horizontal(),
            height: self.height + padding.vertical(),
        }
    }

    /// 四边往里收 `padding`（收过头时大小是 0）。
    pub fn shrink(self, padding: impl Into<Padding>) -> Self {
        let padding = padding.into();
        Self {
            x: self.x + padding.left,
            y: self.y + padding.top,
            width: (self.width - padding.horizontal()).max(0.0),
            height: (self.height - padding.vertical()).max(0.0),
        }
    }
}

impl Add<Vector> for Rectangle {
    type Output = Self;
    fn add(self, vector: Vector) -> Self {
        Self {
            x: self.x + vector.x,
            y: self.y + vector.y,
            ..self
        }
    }
}

impl Sub<Vector> for Rectangle {
    type Output = Self;
    fn sub(self, vector: Vector) -> Self {
        self + -vector
    }
}

impl Mul<f32> for Rectangle {
    type Output = Self;
    fn mul(self, scale: f32) -> Self {
        Self {
            x: self.x * scale,
            y: self.y * scale,
            width: self.width * scale,
            height: self.height * scale,
        }
    }
}

/// 四边的留白。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Padding {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Padding {
    pub const ZERO: Self = Self::new(0.0);

    /// 四边一样。
    pub const fn new(all: f32) -> Self {
        Self {
            top: all,
            right: all,
            bottom: all,
            left: all,
        }
    }

    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

impl From<f32> for Padding {
    fn from(all: f32) -> Self {
        Self::new(all)
    }
}

impl From<u16> for Padding {
    fn from(all: u16) -> Self {
        Self::new(f32::from(all))
    }
}

/// `[上下, 左右]`。
impl From<[f32; 2]> for Padding {
    fn from([vertical, horizontal]: [f32; 2]) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }
}

/// `[上下, 左右]`。
impl From<[u16; 2]> for Padding {
    fn from([vertical, horizontal]: [u16; 2]) -> Self {
        Self::from([f32::from(vertical), f32::from(horizontal)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_overlap_only_where_both_cover() {
        let a = Rectangle::new(Point::new(0.0, 0.0), Size::new(10.0, 10.0));
        let b = Rectangle::new(Point::new(5.0, 5.0), Size::new(10.0, 10.0));
        assert_eq!(
            a.intersection(&b),
            Some(Rectangle::new(Point::new(5.0, 5.0), Size::new(5.0, 5.0)))
        );
        assert_eq!(
            a.union(&b),
            Rectangle::new(Point::ORIGIN, Size::new(15.0, 15.0))
        );
        let far = Rectangle::new(Point::new(20.0, 0.0), Size::new(1.0, 1.0));
        assert!(!a.intersects(&far));
        assert_eq!(a.intersection(&far), None);
        assert!(a.contains(Point::new(0.0, 9.9)));
        assert!(!a.contains(Point::new(10.0, 5.0)));
    }
}
