//! 记下的一步给别的画法（显卡那一路）看的样子：只有画法要的参数，不带 CPU 路自己查的表。别的画法照这里
//! 说的算法算，画出来就和 CPU 路一样。

use std::ops::Range;

use cosmic_text::SwashContent;
use rayon::prelude::*;

use crate::blur::{BlurPlan, Wash};
use crate::corner::RoundedShape;
use crate::glyph::Glyph;
use crate::glyph_run::GlyphRun;
use crate::scene::{Command, Step};
use crate::{Color, Image, Rect};

/// 连续曲率圆角的形状：四条边（可以落在小数像素上）；角从离外角 `extent` 处开始弯，弯成超椭圆
/// |dx|ⁿ + |dy|ⁿ = extentⁿ（n 是 `exponent`，2 就是圆）。一个像素盖住多少按像素中心到边界的有向距离 d
/// 算：`clamp(0.5 − d, 0, 1)`（[`Shape::coverage`]）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub extent: f32,
    pub exponent: f32,
}

/// 一步画什么。坐标都是画布上的物理像素。
pub enum Primitive<'a> {
    /// 直接换成这个颜色，不和底下混。
    Clear {
        rect: Rect,
        color: Color,
    },
    Fill {
        rect: Rect,
        color: Color,
    },
    /// 圆角形状（整像素对齐的、边在小数像素上的都是）。
    Shape {
        shape: Shape,
        color: Color,
    },
    /// 圆角形状里面从原来的换成这个颜色，不和底下混：`strength` 是 1 就全换掉，不到 1 换到那几成；没盖满的像素按
    /// 覆盖率再少换一些。
    Replace {
        shape: Shape,
        color: Color,
        strength: f32,
    },
    /// 一圈边：外框盖住的减去内框盖住的。
    Stroke {
        outer: Shape,
        inner: Shape,
        color: Color,
    },
    /// 按 `frame` 那么大的 8 位覆盖率（一行接一行）盖一块 `color`：图标。`key` 在同样的
    /// 覆盖率上一样、不同的上不同，拿来做缓存的键。`turn` 不是 0 时绕 `frame` 的中心顺时针转这么多
    /// （弧度），按双线性取，盖到 [`Rect::turned`] 那么大。
    Mask {
        frame: Rect,
        coverage: &'a [u8],
        key: MaskKey,
        color: Color,
        turn: f32,
    },
    /// 一行字里挨着的几个字形：灰度的按 `color` 盖，彩色的（表情）照原色画。
    Glyphs {
        glyphs: GlyphStretch<'a>,
        color: Color,
    },
    /// 图片的左上角放在 `origin`，只露出 `frame` 里的部分；`rounded` 是 `frame` 带着圆角（没有圆角时没有）。
    /// 不透明的像素照拷，半透明的混上去；圆角上按覆盖率淡掉。
    Image {
        image: &'a Image,
        origin: (i32, i32),
        frame: Rect,
        rounded: Option<Shape>,
    },
    /// 图片的 `region`（按它的像素算的 x、y、宽、高）按双线性画成 `rect` 那么大，缩小时取面积平均；`frame`、`rounded` 同上。
    ImageRegion {
        image: &'a Image,
        region: [f64; 4],
        rect: Rect,
        frame: Rect,
        rounded: Option<Shape>,
    },
    /// 一帧视频，缩到 `rect` 那么大画（显卡那一路在着色器里换颜色、缩放）。
    Video {
        video: &'a crate::video::VideoFrame,
        rect: Rect,
    },
    /// 圆角矩形 `shape`（角半径 `corner`）做标准差 `sigma` 的高斯模糊以后的样子，按 `color` 的浓淡画；
    /// `caster`（投影子的那个形状）整个盖住的像素不画，它自己随后画在上面。
    Shadow {
        shape: Rect,
        corner: f32,
        sigma: f32,
        caster: Shape,
        color: Color,
    },
    /// 一条折线，`width` 宽，两头和拐角是圆的。
    Polyline {
        points: &'a [(f32, f32)],
        width: f32,
        color: Color,
    },
    /// 半径 `outer` 的圆盘，有 `inner` 时挖掉里面那么大一块。
    Circle {
        center: (f32, f32),
        outer: f32,
        inner: Option<f32>,
        color: Color,
    },
    /// 半径 `radius`、`width` 宽的一段弧，从 `angles.0`（弧度，0 朝右、顺时针为正）转过 `angles.1`，两头是圆的。
    Arc {
        center: (f32, f32),
        radius: f32,
        width: f32,
        angles: (f32, f32),
        color: Color,
    },
    /// 一组：`steps` 先画进一块透明的底，再整块按 `opacity` 混上来，只画在 `area` 里；有 `rounded` 时只露出它里面，
    /// 角上按覆盖率淡掉（和带圆角的图片一样）。
    Group {
        area: Rect,
        opacity: f32,
        steps: &'a [Step],
        rounded: Option<Shape>,
    },
    /// 把 `rect` 上圆角的 `shape` 底下已经画好的按 `plan` 模糊、按 `wash` 盖回去：
    /// 要读已经画好的像素，前面的都画完才做，后面的等它做完。只改这一步的裁剪框里的，取样也只取裁剪框里的。组里的
    /// 不画（读不到组外面画好的）。
    Blur {
        rect: Rect,
        shape: Shape,
        plan: BlurPlan,
        wash: Wash,
    },
    /// 同一块画布上最近糊好的那一份再盖一次（最后放大、盖回去那一步），底下的不用重新读。`rect` 在那次的
    /// [`Primitive::Blur`] 里面，形状、盖的颜色可以不一样。
    BlurAgain {
        rect: Rect,
        shape: Shape,
        wash: Wash,
    },
}

/// [`Primitive::Glyphs`] 的那几个。
pub struct GlyphStretch<'a> {
    origin: (i32, i32),
    run: &'a GlyphRun,
    range: &'a Range<u32>,
}

/// 一个字形的像素，`frame` 那么大：灰度的是 8 位覆盖率，彩色的是非预乘的 RGBA。
pub struct GlyphPixels<'a> {
    pub frame: Rect,
    pub pixels: &'a [u8],
    pub key: MaskKey,
    pub colored: bool,
}

impl<'a> GlyphStretch<'a> {
    /// 有像素的字形；还没光栅化的这时光栅化。
    pub fn iter(&self) -> impl Iterator<Item = GlyphPixels<'a>> + use<'a> {
        let (x, y) = self.origin;
        (self.run.images(self.range)).map(move |(frame, glyph, image)| GlyphPixels {
            frame: frame.translate(x, y),
            pixels: &image.data,
            key: MaskKey::Glyph(glyph.id),
            colored: matches!(image.content, SwashContent::Color),
        })
    }
}

/// 覆盖率蒙版是哪个：存起来的图标（画的人给的键）或者某个字形。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MaskKey {
    Icon(u64),
    Glyph(u64),
}

/// 画之前调：这几步（连同组里的）用到、还没有像素的字形和图片分给画的那几个线程光栅化、缩好。在一个线程上逐个做的话，进一个
/// 新目录一屏一两百个没见过的字、几十张缩略图要十几毫秒。
pub fn ready_pixels(steps: &[Step]) {
    let mut awaited = Awaited::default();
    awaited.collect(steps);
    let Awaited {
        glyphs, mut images, ..
    } = awaited;
    // 一个字形二三十微秒：只有几个时叫别的线程不划算。
    const WORTH_SHARING: usize = 16;
    let pool = crate::scene::pool();
    match pool.filter(|_| glyphs.len() >= WORTH_SHARING) {
        Some(pool) => pool.install(|| {
            glyphs.par_iter().for_each(|glyph| {
                glyph.image();
            });
        }),
        None => glyphs.iter().for_each(|glyph| {
            glyph.image();
        }),
    }
    // 同一张图几处画着：不让几个线程等着同一张。
    images.sort_unstable_by_key(|image| image.identity());
    images.dedup_by_key(|image| image.identity());
    // 一个像素几纳秒，一共不到半毫秒的不叫。只有一张时它自己分成几条缩。
    const PIXELS_WORTH_SHARING: u64 = 128 * 1024;
    match pool.filter(|_| images.len() > 1 && awaited.pixels >= PIXELS_WORTH_SHARING) {
        Some(pool) => pool.install(|| {
            images.par_iter().for_each(|image| {
                image.premultiplied_pixels();
            });
        }),
        None => images.iter().for_each(|image| {
            image.premultiplied_pixels();
        }),
    }
}

/// 画之前还没有像素的。
#[derive(Default)]
struct Awaited<'a> {
    glyphs: Vec<&'a Glyph>,
    images: Vec<&'a Image>,
    /// 缩这些图片一共要碰多少个像素。
    pixels: u64,
}

impl<'a> Awaited<'a> {
    fn collect(&mut self, steps: &'a [Step]) {
        for step in steps {
            match &step.command {
                Command::Glyphs { run, range, .. } => {
                    let unseen = run.glyphs(range).filter(|glyph| !glyph.is_rasterized());
                    self.glyphs.extend(unseen);
                }
                Command::Image { image, .. } => self.add(image),
                Command::ImageRegion { drawn, .. } => self.add(&drawn.image),
                Command::Group { steps, .. } => self.collect(steps),
                _ => {}
            }
        }
    }

    fn add(&mut self, image: &'a Image) {
        if let Some(pixels) = image.yet_to_scale() {
            self.images.push(image);
            self.pixels += pixels;
        }
    }
}

impl Step {
    /// 这一步画什么。字形还没光栅化的这时光栅化；没有像素的字形（空格）没有。
    pub fn primitive(&self) -> Option<Primitive<'_>> {
        Some(match &self.command {
            Command::Clear { rect, color } => Primitive::Clear {
                rect: *rect,
                color: *color,
            },
            Command::FillRect { rect, color } => Primitive::Fill {
                rect: *rect,
                color: *color,
            },
            Command::RoundedRect { shape, color, .. } | Command::Shape { shape, color } => {
                Primitive::Shape {
                    shape: shape.view(),
                    color: *color,
                }
            }
            Command::Replace {
                shape,
                color,
                strength,
                ..
            } => Primitive::Replace {
                shape: shape.view(),
                color: *color,
                strength: *strength,
            },
            Command::Stroke {
                outer,
                inner,
                color,
                ..
            } => Primitive::Stroke {
                outer: outer.view(),
                inner: inner.view(),
                color: *color,
            },
            Command::Mask {
                frame,
                key,
                mask,
                color,
                turn,
            } => Primitive::Mask {
                frame: *frame,
                coverage: mask,
                key: MaskKey::Icon(*key),
                color: *color,
                turn: *turn,
            },
            Command::Glyphs {
                origin,
                run,
                range,
                color,
            } => Primitive::Glyphs {
                glyphs: GlyphStretch {
                    origin: *origin,
                    run,
                    range,
                },
                color: *color,
            },
            Command::Image {
                image,
                origin,
                frame,
                rounded,
            } => Primitive::Image {
                image,
                origin: *origin,
                frame: *frame,
                rounded: rounded.as_ref().map(|(shape, _)| shape.view()),
            },
            Command::ImageRegion {
                drawn,
                frame,
                rounded,
            } => Primitive::ImageRegion {
                image: &drawn.image,
                region: drawn.region,
                rect: drawn.rect,
                frame: *frame,
                rounded: rounded.as_ref().map(|(shape, _)| shape.view()),
            },
            Command::Video { video, rect, .. } => Primitive::Video { video, rect: *rect },
            Command::Shadow { field, color, .. } => {
                let (shape, corner, sigma, caster) = field.params();
                Primitive::Shadow {
                    shape,
                    corner,
                    sigma,
                    caster: caster.view(),
                    color: *color,
                }
            }
            Command::Polyline {
                points,
                width,
                color,
            } => Primitive::Polyline {
                points,
                width: *width,
                color: *color,
            },
            Command::Circle {
                center,
                outer,
                inner,
                color,
            } => Primitive::Circle {
                center: *center,
                outer: *outer,
                inner: *inner,
                color: *color,
            },
            Command::Arc {
                center,
                radius,
                width,
                angles,
                color,
            } => Primitive::Arc {
                center: *center,
                radius: *radius,
                width: *width,
                angles: *angles,
                color: *color,
            },
            Command::Group {
                area,
                opacity,
                steps,
                rounded,
            } => Primitive::Group {
                area: *area,
                opacity: *opacity,
                steps,
                rounded: rounded.as_ref().map(|(shape, _)| shape.view()),
            },
            Command::Blur {
                rect,
                corner,
                frost,
            } => Primitive::Blur {
                rect: *rect,
                shape: RoundedShape::new(*rect, *corner, 0.0).view(),
                plan: BlurPlan::new(frost.sigma),
                wash: frost.wash(),
            },
            Command::BlurAgain {
                rect,
                corner,
                frost,
            } => Primitive::BlurAgain {
                rect: *rect,
                shape: RoundedShape::new(*rect, *corner, 0.0).view(),
                wash: frost.wash(),
            },
        })
    }
}
