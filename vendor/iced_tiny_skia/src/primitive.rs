use crate::core::Rectangle;

#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    /// A path filled with some paint.
    Fill {
        /// The path to fill.
        path: tiny_skia::Path,
        /// The paint to use.
        paint: tiny_skia::Paint<'static>,
        /// The fill rule to follow.
        rule: tiny_skia::FillRule,
    },
    /// A path stroked with some paint.
    Stroke {
        /// The path to stroke.
        path: tiny_skia::Path,
        /// The paint to use.
        paint: tiny_skia::Paint<'static>,
        /// The stroke settings.
        stroke: tiny_skia::Stroke,
    },
}

impl Primitive {
    /// Returns the visible bounds of the [`Primitive`].
    ///
    /// Bennu 补丁：画它会写到的全部像素。变化区域按它算，画的时候也按它判断「整个在裁剪框里、不用遮罩」；
    /// 上游只取路径的范围，描边伸出路径的半个线宽和抗锯齿那一圈不在里面，只重画部分区域时进度环最外
    /// 一圈留着上一帧的颜色。
    pub fn visible_bounds(&self) -> Rectangle {
        let (bounds, reach) = match self {
            Primitive::Fill { path, .. } => (path.bounds(), 0.0),
            Primitive::Stroke { path, stroke, .. } => {
                (path.bounds(), stroke_reach(stroke))
            }
        };

        Rectangle {
            x: bounds.x(),
            y: bounds.y(),
            width: bounds.width(),
            height: bounds.height(),
        }
        .expand(reach + ANTIALIASING_REACH)
    }
}

/// 抗锯齿的边缘像素可以落在路径范围外一个像素里（重画区域按像素边界取整，那一个像素也要算进来）。
const ANTIALIASING_REACH: f32 = 1.0;

/// 描边离路径最远能伸出多少：半个线宽，尖角接头最多再乘斜接上限，方头端点乘 √2。
fn stroke_reach(stroke: &tiny_skia::Stroke) -> f32 {
    let join = match stroke.line_join {
        tiny_skia::LineJoin::Miter | tiny_skia::LineJoin::MiterClip => {
            stroke.miter_limit.max(1.0)
        }
        tiny_skia::LineJoin::Round | tiny_skia::LineJoin::Bevel => 1.0,
    };
    let cap = match stroke.line_cap {
        tiny_skia::LineCap::Square => std::f32::consts::SQRT_2,
        tiny_skia::LineCap::Butt | tiny_skia::LineCap::Round => 1.0,
    };

    stroke.width / 2.0 * join.max(cap)
}
