use crate::core::alignment;
use crate::core::text::{Alignment, Shaping};
use crate::core::{Color, Font, Pixels, Point, Rectangle, Transformation};
use crate::graphics::text::cache::{self, Cache};
use crate::graphics::text::editor;
use crate::graphics::text::font_system;
use crate::graphics::text::paragraph;

use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::hash_map;

#[derive(Debug)]
pub struct Pipeline {
    glyph_cache: GlyphCache,
    cache: RefCell<Cache>,
}

impl Pipeline {
    pub fn new() -> Self {
        Pipeline {
            glyph_cache: GlyphCache::new(),
            cache: RefCell::new(Cache::new()),
        }
    }

    // TODO: Shared engine
    #[allow(dead_code)]
    pub fn load_font(&mut self, bytes: Cow<'static, [u8]>) {
        font_system()
            .write()
            .expect("Write font system")
            .load_font(bytes);

        self.cache = RefCell::new(Cache::new());
    }

    pub fn draw_paragraph(
        &mut self,
        paragraph: &paragraph::Weak,
        position: Point,
        color: Color,
        pixels: &mut tiny_skia::PixmapMut<'_>,
        clip_mask: Option<&tiny_skia::Mask>,
        transformation: Transformation,
    ) {
        let Some(paragraph) = paragraph.upgrade() else {
            return;
        };

        let mut font_system = font_system().write().expect("Write font system");

        draw(
            font_system.raw(),
            &mut self.glyph_cache,
            paragraph.buffer(),
            position,
            color,
            pixels,
            clip_mask,
            transformation,
        );
    }

    pub fn draw_editor(
        &mut self,
        editor: &editor::Weak,
        position: Point,
        color: Color,
        pixels: &mut tiny_skia::PixmapMut<'_>,
        clip_mask: Option<&tiny_skia::Mask>,
        transformation: Transformation,
    ) {
        let Some(editor) = editor.upgrade() else {
            return;
        };

        let mut font_system = font_system().write().expect("Write font system");

        draw(
            font_system.raw(),
            &mut self.glyph_cache,
            editor.buffer(),
            position,
            color,
            pixels,
            clip_mask,
            transformation,
        );
    }

    pub fn draw_cached(
        &mut self,
        content: &str,
        bounds: Rectangle,
        color: Color,
        size: Pixels,
        line_height: Pixels,
        font: Font,
        align_x: Alignment,
        align_y: alignment::Vertical,
        shaping: Shaping,
        pixels: &mut tiny_skia::PixmapMut<'_>,
        clip_mask: Option<&tiny_skia::Mask>,
        transformation: Transformation,
    ) {
        let line_height = f32::from(line_height);

        let mut font_system = font_system().write().expect("Write font system");
        let font_system = font_system.raw();

        let key = cache::Key {
            bounds: bounds.size(),
            content,
            font,
            size: size.into(),
            line_height,
            shaping,
            align_x,
        };

        let (_, entry) = self.cache.get_mut().allocate(font_system, key);

        let width = entry.min_bounds.width;
        let height = entry.min_bounds.height;

        let x = match align_x {
            Alignment::Default | Alignment::Left | Alignment::Justified => {
                bounds.x
            }
            Alignment::Center => bounds.x - width / 2.0,
            Alignment::Right => bounds.x - width,
        };

        let y = match align_y {
            alignment::Vertical::Top => bounds.y,
            alignment::Vertical::Center => bounds.y - height / 2.0,
            alignment::Vertical::Bottom => bounds.y - height,
        };

        draw(
            font_system,
            &mut self.glyph_cache,
            &entry.buffer,
            Point::new(x, y),
            color,
            pixels,
            clip_mask,
            transformation,
        );
    }

    pub fn draw_raw(
        &mut self,
        buffer: &cosmic_text::Buffer,
        position: Point,
        color: Color,
        pixels: &mut tiny_skia::PixmapMut<'_>,
        clip_mask: Option<&tiny_skia::Mask>,
        transformation: Transformation,
    ) {
        let mut font_system = font_system().write().expect("Write font system");

        draw(
            font_system.raw(),
            &mut self.glyph_cache,
            buffer,
            position,
            color,
            pixels,
            clip_mask,
            transformation,
        );
    }

    pub fn trim_cache(&mut self) {
        self.cache.get_mut().trim();
        self.glyph_cache.trim();
    }
}

fn draw(
    font_system: &mut cosmic_text::FontSystem,
    glyph_cache: &mut GlyphCache,
    buffer: &cosmic_text::Buffer,
    position: Point,
    color: Color,
    pixels: &mut tiny_skia::PixmapMut<'_>,
    clip_mask: Option<&tiny_skia::Mask>,
    transformation: Transformation,
) {
    let position = position * transformation;

    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let physical_glyph = glyph.physical(
                (position.x, position.y),
                transformation.scale_factor(),
            );

            if let Some((buffer, placement)) = glyph_cache.allocate(
                physical_glyph.cache_key,
                glyph.color_opt.map(from_color).unwrap_or(color),
                font_system,
            ) {
                let pixmap = tiny_skia::PixmapRef::from_bytes(
                    buffer,
                    placement.width,
                    placement.height,
                )
                .expect("Create glyph pixel map");

                let opacity = color.a
                    * glyph
                        .color_opt
                        .map(|c| c.a() as f32 / 255.0)
                        .unwrap_or(1.0);

                pixels.draw_pixmap(
                    physical_glyph.x + placement.left,
                    physical_glyph.y - placement.top
                        + (run.line_y * transformation.scale_factor()).round()
                            as i32,
                    pixmap,
                    &tiny_skia::PixmapPaint {
                        opacity,
                        ..tiny_skia::PixmapPaint::default()
                    },
                    tiny_skia::Transform::identity(),
                    clip_mask,
                );
            }
        }
    }
}

fn from_color(color: cosmic_text::Color) -> Color {
    let [r, g, b, a] = color.as_rgba();

    Color::from_rgba8(r, g, b, a as f32 / 255.0)
}

/// 光栅化过的字形，按字形和颜色记。
#[derive(Debug)]
struct GlyphCache {
    /// 没有像素的字形（空格这类 0 尺寸的、swash 给不出图像的）也记成 `None`：不记的话每一帧、
    /// 每一行里的每个空格都要重新光栅化一遍（2026-12-09 软件渲染下滚动列表，三分之一的 CPU
    /// 花在给空格重跑字体的 hinting 程序上）。
    entries: FxHashMap<
        (cosmic_text::CacheKey, [u8; 3]),
        Option<(Vec<u32>, cosmic_text::Placement)>,
    >,
    recently_used: FxHashSet<(cosmic_text::CacheKey, [u8; 3])>,
    trim_count: usize,
    /// swash 的光栅化状态（含每个字体、字号的 hinting 实例）一直留着：每次新建都要把字体的
    /// hinting 程序从头跑一遍，比光栅化一个字形本身贵得多。
    swash: cosmic_text::SwashCache,
}

impl GlyphCache {
    const TRIM_INTERVAL: usize = 300;
    const CAPACITY_LIMIT: usize = 16 * 1024;

    fn new() -> Self {
        GlyphCache {
            entries: FxHashMap::default(),
            recently_used: FxHashSet::default(),
            trim_count: 0,
            swash: cosmic_text::SwashCache::new(),
        }
    }

    fn allocate(
        &mut self,
        cache_key: cosmic_text::CacheKey,
        color: Color,
        font_system: &mut cosmic_text::FontSystem,
    ) -> Option<(&[u8], cosmic_text::Placement)> {
        let [r, g, b, _a] = color.into_rgba8();
        let key = (cache_key, [r, g, b]);

        if let hash_map::Entry::Vacant(entry) = self.entries.entry(key) {
            let _ = entry.insert(rasterize(
                &mut self.swash,
                font_system,
                cache_key,
                [r, g, b],
            ));
        }

        let _ = self.recently_used.insert(key);

        self.entries.get(&key)?.as_ref().map(|(buffer, placement)| {
            (bytemuck::cast_slice(buffer.as_slice()), *placement)
        })
    }

    pub fn trim(&mut self) {
        if self.trim_count > Self::TRIM_INTERVAL
            || self.recently_used.len() >= Self::CAPACITY_LIMIT
        {
            self.entries
                .retain(|key, _| self.recently_used.contains(key));

            self.recently_used.clear();

            self.entries.shrink_to(Self::CAPACITY_LIMIT);
            self.recently_used.shrink_to(Self::CAPACITY_LIMIT);

            self.trim_count = 0;
        } else {
            self.trim_count += 1;
        }
    }
}

/// 把一个字形光栅化成预乘过的 BGRA 像素；没有像素可画时是 `None`。
fn rasterize(
    swash: &mut cosmic_text::SwashCache,
    font_system: &mut cosmic_text::FontSystem,
    cache_key: cosmic_text::CacheKey,
    [r, g, b]: [u8; 3],
) -> Option<(Vec<u32>, cosmic_text::Placement)> {
    // TODO: Outline support
    let image = swash.get_image_uncached(font_system, cache_key)?;

    let glyph_size =
        image.placement.width as usize * image.placement.height as usize;

    if glyph_size == 0 {
        return None;
    }

    let mut buffer = vec![0u32; glyph_size];

    match image.content {
        cosmic_text::SwashContent::Mask => {
            let mut i = 0;

            // TODO: Blend alpha

            for _y in 0..image.placement.height {
                for _x in 0..image.placement.width {
                    buffer[i] = bytemuck::cast(
                        tiny_skia::ColorU8::from_rgba(b, g, r, image.data[i])
                            .premultiply(),
                    );

                    i += 1;
                }
            }
        }
        cosmic_text::SwashContent::Color => {
            let mut i = 0;

            for _y in 0..image.placement.height {
                for _x in 0..image.placement.width {
                    // TODO: Blend alpha
                    buffer[i >> 2] = bytemuck::cast(
                        tiny_skia::ColorU8::from_rgba(
                            image.data[i + 2],
                            image.data[i + 1],
                            image.data[i],
                            image.data[i + 3],
                        )
                        .premultiply(),
                    );

                    i += 4;
                }
            }
        }
        cosmic_text::SwashContent::SubpixelMask => {
            // TODO
        }
    }

    Some((buffer, image.placement))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 画过的每个字形都留在缓存里，连空格这种没有像素的也记着「不用画」：漏记的字形每一帧都要
    /// 重新光栅化、重跑字体的 hinting 程序。
    #[test]
    fn every_drawn_glyph_is_remembered_including_ones_without_pixels() {
        let mut fonts = font_system().write().expect("Write font system");
        let fonts = fonts.raw();
        let mut buffer = cosmic_text::Buffer::new(
            fonts,
            cosmic_text::Metrics::new(16.0, 20.0),
        );
        buffer.set_text(
            fonts,
            "a b",
            &cosmic_text::Attrs::new()
                .family(cosmic_text::Family::Name("Fira Sans")),
            cosmic_text::Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(fonts, false);
        let mut pixels = tiny_skia::Pixmap::new(64, 32).expect("Create pixmap");
        let mut cache = GlyphCache::new();

        draw(
            fonts,
            &mut cache,
            &buffer,
            Point::ORIGIN,
            Color::BLACK,
            &mut pixels.as_mut(),
            None,
            Transformation::IDENTITY,
        );

        let drawn: Vec<_> = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| (glyph.physical((0.0, 0.0), 1.0).cache_key, [0, 0, 0]))
            .collect();
        assert_eq!(drawn.len(), 3);
        for key in &drawn {
            assert!(cache.entries.contains_key(key), "{key:?} was not remembered");
        }
        assert_eq!(cache.entries.values().filter(|entry| entry.is_none()).count(), 1);
    }
}
