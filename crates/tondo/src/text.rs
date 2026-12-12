use std::collections::HashMap;
use std::rc::Rc;

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight,
};

use crate::{Color, Painter};

/// 行高是字号的这么多倍。
const LINE_HEIGHT: f32 = 1.35;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontWeight {
    Regular,
    Medium,
    Semibold,
    Bold,
}

impl FontWeight {
    fn to_cosmic(self) -> Weight {
        match self {
            FontWeight::Regular => Weight::NORMAL,
            FontWeight::Medium => Weight::MEDIUM,
            FontWeight::Semibold => Weight::SEMIBOLD,
            FontWeight::Bold => Weight::BOLD,
        }
    }
}

/// 字体库、排版和字形光栅化缓存。一个窗口一份，所有文字共用。
pub struct TextSystem {
    fonts: FontSystem,
    rasterizer: SwashCache,
    ellipses: HashMap<(u32, FontWeight), Rc<TextLine>>,
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    /// 字体跟随系统，汉字等按界面语言回退到黑体（见 [`crate::fonts`]）。
    pub fn new() -> Self {
        let (fonts, _) = crate::fonts::adopt_system_fonts(FontSystem::new(), "", "");
        Self {
            fonts,
            rasterizer: SwashCache::new(),
            ellipses: HashMap::new(),
        }
    }

    /// 排好一行字。`size` 是物理像素下的字号：按真实像素排、按真实像素光栅化，缩放时才不发虚。
    pub fn line(&mut self, text: &str, size: f32, weight: FontWeight) -> TextLine {
        let metrics = Metrics::new(size, (size * LINE_HEIGHT).ceil());
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(weight.to_cosmic());
        let mut buffer = Buffer::new(&mut self.fonts, metrics);
        buffer.set_text(&mut self.fonts, text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.fonts, false);
        let width = buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max);
        TextLine {
            buffer,
            width,
            height: metrics.line_height,
            size,
            weight,
        }
    }

    fn ellipsis(&mut self, size: f32, weight: FontWeight) -> Rc<TextLine> {
        if let Some(line) = self.ellipses.get(&(size.to_bits(), weight)) {
            return Rc::clone(line);
        }
        let line = Rc::new(self.line("…", size, weight));
        self.ellipses
            .insert((size.to_bits(), weight), Rc::clone(&line));
        line
    }
}

/// 排好的一行字，画的时候只换颜色和位置，不重新排。
pub struct TextLine {
    buffer: Buffer,
    width: f32,
    height: f32,
    size: f32,
    weight: FontWeight,
}

impl TextLine {
    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    /// 以行框左上角为原点画整行。
    pub fn draw(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        x: i32,
        top: i32,
        color: Color,
    ) {
        self.draw_glyphs(painter, text, (x, top), color, f32::INFINITY);
    }

    /// 宽度超过 `max_width` 时截断，末尾加省略号。
    pub fn draw_fitted(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        x: i32,
        top: i32,
        max_width: i32,
        color: Color,
    ) {
        if self.width <= max_width as f32 {
            self.draw(painter, text, x, top, color);
            return;
        }
        let ellipsis = text.ellipsis(self.size, self.weight);
        let limit = max_width as f32 - ellipsis.width;
        let end = self.draw_glyphs(painter, text, (x, top), color, limit);
        ellipsis.draw(painter, text, x + end.round() as i32, top, color);
    }

    /// 字节位置 `byte` 前面的光标落在行内的横坐标。
    /// 离 `x` 最近的字和字之间的位置（字节）：点在一个字的左半边落到它前面，右半边落到后面。
    pub fn byte_at(&self, x: f32) -> usize {
        let mut end = 0;
        for run in self.buffer.layout_runs() {
            for glyph in run.glyphs {
                if x < glyph.x + glyph.w / 2.0 {
                    return glyph.start;
                }
                end = glyph.end;
            }
        }
        end
    }

    pub fn x_at(&self, byte: usize) -> f32 {
        let mut line_end = 0.0;
        for run in self.buffer.layout_runs() {
            for glyph in run.glyphs {
                if byte <= glyph.start {
                    return glyph.x;
                }
            }
            line_end = run.line_w;
        }
        line_end
    }

    /// 画到右边缘超过 `limit` 的第一个字形为止，返回画到的右边缘。
    fn draw_glyphs(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        color: Color,
        limit: f32,
    ) -> f32 {
        let mut drawn_until = 0.0;
        for run in self.buffer.layout_runs() {
            let baseline = run.line_y.round() as i32;
            for glyph in run.glyphs {
                if glyph.x + glyph.w > limit {
                    return drawn_until;
                }
                drawn_until = glyph.x + glyph.w;
                let physical = glyph.physical((origin.0 as f32, origin.1 as f32), 1.0);
                let Some(image) = text
                    .rasterizer
                    .get_image(&mut text.fonts, physical.cache_key)
                else {
                    continue;
                };
                let x = physical.x + image.placement.left;
                let y = physical.y + baseline - image.placement.top;
                let size = (image.placement.width, image.placement.height);
                match image.content {
                    SwashContent::Mask => painter.draw_mask(x, y, size, &image.data, color),
                    SwashContent::Color => painter.draw_rgba(x, y, size, &image.data),
                    // 只按灰度光栅化，不会出现分色蒙版。
                    SwashContent::SubpixelMask => {}
                }
            }
        }
        drawn_until
    }
}
