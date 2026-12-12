use std::collections::HashMap;
use std::rc::Rc;

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight,
};

use crate::{Color, Painter};

/// 排一段字用哪种排法。纯 ASCII 的（日期、大小、英文名）用简单的：不找回退字体、不做复杂的字形
/// 替换，快好几倍，界面字体都有这些字；别的（中文、带音调的字母、表情）要完整排，否则成方框、
/// 拆开。列表一屏几十行，每行几段字，第一次进来全要排，这一刀省掉大半。
pub(crate) fn shaping_for(text: &str) -> Shaping {
    if text.is_ascii() {
        Shaping::Basic
    } else {
        Shaping::Advanced
    }
}

/// 行高是字号的这么多倍。
pub(crate) const LINE_HEIGHT: f32 = 1.35;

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
    pub(crate) fonts: FontSystem,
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

    pub(crate) fn attrs(weight: FontWeight) -> Attrs<'static> {
        Attrs::new()
            .family(Family::SansSerif)
            .weight(weight.to_cosmic())
    }

    /// 排好一行字。`size` 是物理像素下的字号：按真实像素排、按真实像素光栅化，缩放时才不发虚。
    pub fn line(&mut self, text: &str, size: f32, weight: FontWeight) -> TextLine {
        let metrics = Metrics::new(size, (size * LINE_HEIGHT).ceil());
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(weight.to_cosmic());
        let mut buffer = Buffer::new(&mut self.fonts, metrics);
        buffer.set_text(&mut self.fonts, text, &attrs, shaping_for(text), None);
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

    /// 排好一行分几段的字（搜索结果里标出匹配的那几个字）：各段自己的粗细，画的时候各段自己的
    /// 颜色（[`TextLine::draw_spans`]，按段的先后给）。
    pub fn rich_line(&mut self, spans: &[(&str, FontWeight)], size: f32) -> TextLine {
        let metrics = Metrics::new(size, (size * LINE_HEIGHT).ceil());
        let weight = spans
            .first()
            .map_or(FontWeight::Regular, |(_, weight)| *weight);
        // 和 [`shaping_for`] 一样：全是 ASCII 的用简单的排法。
        let shaping = if spans.iter().all(|(text, _)| text.is_ascii()) {
            Shaping::Basic
        } else {
            Shaping::Advanced
        };
        let mut buffer = Buffer::new(&mut self.fonts, metrics);
        let attrs = spans
            .iter()
            .enumerate()
            .map(|(index, (text, weight))| (*text, Self::attrs(*weight).metadata(index)));
        buffer.set_rich_text(&mut self.fonts, attrs, &Self::attrs(weight), shaping, None);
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
        draw_runs(
            &self.buffer,
            painter,
            text,
            (x, top),
            &[color],
            f32::INFINITY,
        );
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
        self.draw_spans(painter, text, (x, top), max_width, &[color]);
    }

    /// 分段排的字（[`TextSystem::rich_line`]）各段用自己的颜色画，`colors` 按段的先后给；宽度超过
    /// `max_width` 时截断，省略号用截断处那一段的颜色。只有一段的就是 [`Self::draw_fitted`]。
    pub fn draw_spans(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        (x, top): (i32, i32),
        max_width: i32,
        colors: &[Color],
    ) {
        if self.width <= max_width as f32 {
            draw_runs(&self.buffer, painter, text, (x, top), colors, f32::INFINITY);
            return;
        }
        let ellipsis = text.ellipsis(self.size, self.weight);
        let limit = max_width as f32 - ellipsis.width;
        let end = draw_runs(&self.buffer, painter, text, (x, top), colors, limit);
        let cut = self
            .buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter())
            .find(|glyph| glyph.x + glyph.w > limit)
            .map_or(0, |glyph| glyph.metadata);
        let color = colors[cut.min(colors.len() - 1)];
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
}

/// 画 `buffer` 里排好的字：画到右边缘超过 `limit` 的第一个字形为止，返回画到的右边缘。只画和
/// 画笔裁剪范围上下相交的行：长文章重画一小块时不用把每个字都过一遍。每个字按它所在的段
/// （排的时候记在字形上）取 `colors` 里的颜色，没分段的都是第 0 段。
pub(crate) fn draw_runs(
    buffer: &Buffer,
    painter: &mut Painter,
    text: &mut TextSystem,
    origin: (i32, i32),
    colors: &[Color],
    limit: f32,
) -> f32 {
    let clip = painter.clip();
    let mut drawn_until = 0.0;
    for run in buffer.layout_runs() {
        let top = origin.1 as f32 + run.line_top;
        if top + run.line_height < clip.y as f32 || top > clip.bottom() as f32 {
            continue;
        }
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
            let color = colors[glyph.metadata.min(colors.len() - 1)];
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

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
