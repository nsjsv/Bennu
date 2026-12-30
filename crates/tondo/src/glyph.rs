//! 字形光栅化：排版只给出用哪个字体的哪个字形，像素等第一次真要画到它时，在画那一条的线程上
//! 光栅化。进一个新目录一屏几十个没见过的汉字，一个个在界面线程上光栅化要一两毫秒；这样分给
//! 画的那几个线程，谁碰到谁做，同一个字形只做一次。

use std::cell::RefCell;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::sync::{Arc, OnceLock};

use cosmic_text::{CacheKey, CacheKeyFlags, Font, SwashImage};
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Angle, Format, Transform, Vector};

thread_local! {
    /// 光栅化器的缓存（字体的轮廓、提示指令），每个画的线程一份。
    static SCALER: RefCell<ScaleContext> = RefCell::new(ScaleContext::new());
}

pub(crate) struct Glyph {
    key: CacheKey,
    /// 哪个字形（哪个字体的哪个字、多大、落在像素的哪个小数位置），拿来做缓存的键。撞了会画成别的字，所以用
    /// 标准库那种慢一点、不会撞的算法；显卡那一路每帧每个字都要用，建的时候就算好。
    pub(crate) id: u64,
    font: Arc<Font>,
    image: OnceLock<Option<SwashImage>>,
}

impl Glyph {
    pub(crate) fn new(key: CacheKey, font: Arc<Font>) -> Self {
        Self {
            key,
            id: BuildHasherDefault::<DefaultHasher>::default().hash_one(key),
            font,
            image: OnceLock::new(),
        }
    }

    /// 已经光栅化过了。
    pub(crate) fn is_rasterized(&self) -> bool {
        self.image.get().is_some()
    }

    /// 光栅化好的字形，第一次问时才做；没有轮廓、位图的字形（空格）没有。
    pub(crate) fn image(&self) -> Option<&SwashImage> {
        self.image
            .get_or_init(|| SCALER.with_borrow_mut(|context| render(context, &self.font, self.key)))
            .as_ref()
    }
}

/// 和排版库自带的光栅化一样的设置（同样的像素），只是字体由调用方先找好：找字体要改字体库，
/// 只能在界面线程上做。
fn render(context: &mut ScaleContext, font: &Font, key: CacheKey) -> Option<SwashImage> {
    let weight_axis = swash::Tag::from_be_bytes(*b"wght");
    let variable_weight = font.as_swash().variations().find_by_tag(weight_axis);
    let mut builder = context
        .builder(font.as_swash())
        .size(f32::from_bits(key.font_size_bits))
        .hint(!key.flags.contains(CacheKeyFlags::DISABLE_HINTING));
    if let Some(variation) = variable_weight {
        builder = builder.variations(std::iter::once(swash::Setting {
            tag: weight_axis,
            value: f32::from(key.font_weight.0).clamp(variation.min_value(), variation.max_value()),
        }));
    }
    let mut scaler = builder.build();
    let offset = if key.flags.contains(CacheKeyFlags::PIXEL_FONT) {
        Vector::new(
            key.x_bin.as_float().round() + 1.0,
            key.y_bin.as_float().round(),
        )
    } else {
        Vector::new(key.x_bin.as_float(), key.y_bin.as_float())
    };
    Render::new(&[
        Source::ColorOutline(0),
        Source::ColorBitmap(StrikeWith::BestFit),
        Source::Outline,
    ])
    .format(Format::Alpha)
    .offset(offset)
    .transform(
        key.flags
            .contains(CacheKeyFlags::FAKE_ITALIC)
            .then(|| Transform::skew(Angle::from_degrees(14.0), Angle::from_degrees(0.0))),
    )
    .render(&mut scaler, key.glyph_id)
}
