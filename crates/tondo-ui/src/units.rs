//! 尺寸：控件说自己要多大（逻辑像素），排版在物理像素上算。

/// 一个方向上控件要多大。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Length {
    /// 按内容。
    #[default]
    Hug,
    /// 固定的逻辑像素。
    Fixed(f32),
    /// 占满剩下的空间，带比例：`Fill(2.0)` 分到 `Fill(1.0)` 的两倍。
    Fill(f32),
    /// 按内容，排不下时先让：一排里在按内容、固定的后面量，只拿它们剩下的。对话框里的滚动区用它：框按内容
    /// 高，窗口矮时只有它变矮，底下的按钮还在框里。
    Shrink,
}

impl From<f32> for Length {
    fn from(logical: f32) -> Self {
        Length::Fixed(logical)
    }
}

impl From<i32> for Length {
    fn from(logical: i32) -> Self {
        Length::Fixed(logical as f32)
    }
}

/// 占满剩下的空间。
pub fn fill() -> Length {
    Length::Fill(1.0)
}

/// 按比例占剩下的空间。
pub fn share(weight: f32) -> Length {
    Length::Fill(weight)
}

/// 控件在两个方向上要多大。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub width: Length,
    pub height: Length,
}

/// 四边的留白（逻辑像素）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const ZERO: Edges = Edges::all(0.0);

    pub const fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    pub const fn symmetric(vertical: f32, horizontal: f32) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }

    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

impl From<f32> for Edges {
    fn from(value: f32) -> Self {
        Edges::all(value)
    }
}

impl From<i32> for Edges {
    fn from(value: i32) -> Self {
        Edges::all(value as f32)
    }
}

/// 物理像素下的尺寸（小数，排完才取整）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extent {
    pub width: f32,
    pub height: f32,
}

impl Extent {
    pub const ZERO: Extent = Extent {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// 父控件给子控件的空间：至少多大、至多多大（物理像素，上限可以是无穷大）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraints {
    pub min: Extent,
    pub max: Extent,
}

impl Constraints {
    /// 至多这么大，多小都行。
    pub const fn new(width: f32, height: f32) -> Self {
        Self {
            min: Extent::ZERO,
            max: Extent::new(width, height),
        }
    }

    /// 就这么大：窗口给根控件、列表给每一行。
    pub const fn tight(width: f32, height: f32) -> Self {
        Self {
            min: Extent::new(width, height),
            max: Extent::new(width, height),
        }
    }

    /// 按两个方向的长度要求和内容大小定出尺寸，再夹进约束里。
    pub fn fit(&self, frame: Frame, content: Extent, scale: f32) -> Extent {
        Extent::new(
            resolve(frame.width, content.width, self.max.width, scale)
                .clamp(self.min.width, self.max.width),
            resolve(frame.height, content.height, self.max.height, scale)
                .clamp(self.min.height, self.max.height),
        )
    }

    /// 子控件能用的空间：自己的长度定死了（固定）的方向按自己的大小，按内容、占满的方向照旧按上限；
    /// 下限不往下传。只按上限给的话，固定宽的一列里占满的子控件会按父控件的宽撑出这一列。
    pub fn inside(&self, frame: Frame, scale: f32) -> Constraints {
        let most = self.fit(frame, self.max, scale);
        Constraints::new(most.width, most.height)
    }

    /// 四边各缩进一些，给子控件用；下限不往下传，子控件多小都行。
    pub fn shrink(&self, horizontal: f32, vertical: f32) -> Constraints {
        Constraints::new(
            (self.max.width - horizontal).max(0.0),
            (self.max.height - vertical).max(0.0),
        )
    }
}

pub use tondo::Axis;

/// 在交叉方向（横排里的上下、竖排里的左右）上怎么对齐。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

impl Align {
    /// 在 `room` 那么大的地方放 `size` 那么大的东西，离起点多远。
    pub fn offset(self, room: f32, size: f32) -> f32 {
        match self {
            Align::Start => 0.0,
            Align::Center => ((room - size) / 2.0).max(0.0),
            Align::End => (room - size).max(0.0),
        }
    }
}

/// 一个方向的长度要求、内容的大小和可用空间定出这个方向的尺寸（物理像素）。
fn resolve(length: Length, content: f32, available: f32, scale: f32) -> f32 {
    match length {
        Length::Hug | Length::Shrink => content.min(available),
        Length::Fixed(logical) => logical * scale,
        Length::Fill(_) => {
            if available.is_finite() {
                available
            } else {
                content
            }
        }
    }
}
