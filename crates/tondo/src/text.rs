use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FontSystem, LayoutGlyph, Metrics, Shaping, Style, Weight,
};
use rustc_hash::FxHashMap;

use crate::fonts::interface_fonts;
use crate::glyph::Glyph;
use crate::glyph_run::{record_line, record_row, GlyphPaint, GlyphRun, Placed};
use crate::{Color, Painter, Rect};

/// 简单的排法认的字（[`is_plain`]）去掉控制字符剩下的头一个、最后一个：空格到 `~`。
const FIRST_LETTER: u8 = b' ';
const LAST_LETTER: u8 = b'~';

fn is_plain(text: &str) -> bool {
    text.is_ascii() && !text.contains('\t')
}

/// 排一段字用哪种排法。纯 ASCII 的（日期、大小、英文名）用简单的：不找回退字体、不做复杂的字形
/// 替换，快好几倍，界面字体都有这些字；别的（中文、带音调的字母、表情）要完整排，否则成方框、
/// 拆开。列表一屏几十行，每行几段字，第一次进来全要排，这一刀省掉大半。Tab 也要完整排：字体里没有它的字形，
/// 简单的排法画成方框，宽也不对。
pub(crate) fn shaping_for(text: &str) -> Shaping {
    if is_plain(text) {
        Shaping::Basic
    } else {
        Shaping::Advanced
    }
}

/// 只画成一行的字里，换行、控制字符换成看得见的符号（␊、␛）。排版库见了换行就另起一行，行框只有一行高，后面的字就都
/// 看不见了；别的控制字符有的字体给空白，看着像没有。文件名里都可以有。Tab 照样排成一段空。
pub(crate) fn visible_controls(text: &str) -> Cow<'_, str> {
    let symbol = |c: char| match c {
        '\t' => None,
        '\0'..='\x1f' => char::from_u32(0x2400 + u32::from(c)),
        '\x7f' => Some('\u{2421}'),
        '\u{85}' | '\u{2028}' | '\u{2029}' => Some('\u{2424}'),
        _ => None,
    };
    match text.contains(|c| symbol(c).is_some()) {
        true => Cow::Owned(text.chars().map(|c| symbol(c).unwrap_or(c)).collect()),
        false => Cow::Borrowed(text),
    }
}

/// 字号 `size`（物理像素）的字一行多高。
pub fn line_height(size: f32) -> f32 {
    (size * 1.35).ceil()
}

/// 一个 Tab 几个空格宽：代码里缩进看得出层次，又不把一行推出老远。
pub(crate) const TAB_WIDTH: u16 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontWeight {
    #[default]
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

/// 一段字里一截的字体（[`TextSystem::rich_paragraph`]）：粗细、斜体、等宽、上下标。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FontStyle {
    pub weight: FontWeight,
    pub italic: bool,
    pub monospace: bool,
    pub level: Level,
    /// 末尾的字后面多空出 [`GAP`]：画着边的一截（键帽）和旁边的字隔开。只有分截排的段落照它
    /// （[`TextSystem::rich_paragraph`]）。
    pub gap: bool,
}

/// [`FontStyle::gap`] 空出多宽，几个字号。
pub const GAP: f32 = 0.3;

/// 一截字在这一行里站多高。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Level {
    #[default]
    Baseline,
    /// 上标：小一号，抬高。
    Above,
    /// 下标：小一号，放低。
    Below,
    /// 不画字，空出这么宽、这么高（物理像素）的一块放别的东西（一行字中间的图），这一行跟着变高。这一截是一个
    /// U+FFFC：前后都能折行。
    Room(u32, u32),
}

impl From<FontWeight> for FontStyle {
    fn from(weight: FontWeight) -> Self {
        FontStyle {
            weight,
            ..FontStyle::default()
        }
    }
}

/// 字体库、排版和字形光栅化缓存。一个运行时一份，所有窗口、所有文字共用。
pub struct TextSystem {
    fonts: Fonts,
    /// 用到过的字形（见 [`crate::glyph`]）；找不到字体的是 `None`。
    glyphs: FxHashMap<CacheKey, Option<Arc<Glyph>>>,
    ellipses: HashMap<(u32, FontWeight), Rc<TextLine>>,
    /// 各种粗细的字母表（[`Self::plain_glyphs`]），字号为 1 时的，从 [`FIRST_LETTER`] 起一个字一个字形。
    alphabets: HashMap<FontWeight, Rc<Laid>>,
    /// 界面字体、等宽字体各自的基线（[`Self::baseline`]），字号为 1 时的。
    baselines: [Option<f32>; 2],
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSystem {
    /// 字体照整个进程共用的那一份（[`interface_fonts`]）。字体在另一个线程上读，头一次排字时才等它。
    pub fn new() -> Self {
        Self {
            fonts: Fonts::load(),
            glyphs: FxHashMap::default(),
            ellipses: HashMap::new(),
            alphabets: HashMap::new(),
            baselines: [None; 2],
        }
    }

    pub(crate) fn fonts(&mut self) -> &mut FontSystem {
        self.fonts.get()
    }

    fn glyph(&mut self, key: CacheKey) -> Option<Arc<Glyph>> {
        let Self { fonts, glyphs, .. } = self;
        glyphs
            .entry(key)
            .or_insert_with(|| {
                let font = fonts.get().get_font(key.font_id, key.font_weight);
                font.map(|font| Arc::new(Glyph::new(key, font)))
            })
            .clone()
    }

    /// 排好的一行备成画的时候用的。
    pub(crate) fn glyph_run(&mut self, glyphs: &[LayoutGlyph]) -> Arc<GlyphRun> {
        let placed = glyphs.iter().map(|glyph| {
            let physical = glyph.physical((0.0, 0.0), 1.0);
            Placed {
                at: (physical.x, physical.y),
                glyph: self.glyph(physical.cache_key),
            }
        });
        Arc::new(GlyphRun::new(glyphs, placed.collect()))
    }

    pub(crate) fn attrs(style: impl Into<FontStyle>) -> Attrs<'static> {
        let style = style.into();
        let family = match style.monospace {
            true => Family::Monospace,
            false => Family::SansSerif,
        };
        let slant = match style.italic {
            true => Style::Italic,
            false => Style::Normal,
        };
        Attrs::new()
            .family(family)
            .weight(style.weight.to_cosmic())
            .style(slant)
    }

    /// 字号 `size` 的一行字，基线在这一行正中间往下多少。只看界面字体（或者等宽字体）自己的高低：排版库按这一行
    /// 用到的所有字体算，混进一个汉字、一个符号，这一行就比旁边的高一点低一点。
    pub(crate) fn baseline(&mut self, size: f32, monospace: bool) -> f32 {
        let of_one = match self.baselines[usize::from(monospace)] {
            Some(known) => known,
            None => {
                let attrs = Self::attrs(FontStyle {
                    monospace,
                    ..FontStyle::default()
                });
                let fonts = self.fonts();
                let mut buffer = Buffer::new(fonts, Metrics::new(1.0, 1.0));
                buffer.set_text(fonts, "x", &attrs, Shaping::Basic, None);
                buffer.shape_until_scroll(fonts, false);
                let run = buffer.layout_runs().next().expect("排了一个字");
                *self.baselines[usize::from(monospace)].insert(run.line_y - 0.5)
            }
        };
        of_one * size
    }

    /// 排好一行字。`size` 是物理像素下的字号：按真实像素排、按真实像素光栅化，缩放时才不发虚。
    pub fn line(&mut self, text: &str, size: f32, weight: FontWeight) -> TextLine {
        let text = visible_controls(text);
        let laid = match is_plain(&text) {
            true => self.plain_row(&text, size, weight),
            false => self.shaped_row(&text, size, weight),
        };
        self.text_line(laid, size, weight, false)
    }

    fn text_line(
        &mut self,
        laid: Laid,
        size: f32,
        weight: FontWeight,
        monospace: bool,
    ) -> TextLine {
        TextLine {
            glyphs: laid.glyphs,
            width: laid.width,
            stature: laid.stature,
            height: line_height(size),
            baseline: self.baseline(size, monospace),
            size,
            weight,
            run: OnceCell::new(),
        }
    }

    /// 简单的排法里一个字什么样和旁边是什么字无关，多宽只跟着字号走：整张字母表排一次，之后照着一个个接起来。
    /// 日期、大小这些一屏几百个，个个从头排光这一样就要一毫秒。
    fn plain_row(&mut self, text: &str, size: f32, weight: FontWeight) -> Laid {
        let alphabet = match self.alphabets.get(&weight) {
            Some(alphabet) => Rc::clone(alphabet),
            None => {
                let letters: String = (FIRST_LETTER..=LAST_LETTER).map(char::from).collect();
                let alphabet = Rc::new(self.shaped_row(&letters, 1.0, weight));
                self.alphabets.insert(weight, Rc::clone(&alphabet));
                alphabet
            }
        };
        let mut width = 0.0;
        let glyphs = (text.bytes().enumerate())
            .map(|(at, letter)| {
                let mut glyph = alphabet.glyphs[usize::from(letter - FIRST_LETTER)].clone();
                (glyph.start, glyph.end) = (at, at + 1);
                glyph.font_size = size;
                glyph.x = width;
                glyph.w *= size;
                width += glyph.w;
                glyph
            })
            .collect();
        Laid {
            glyphs,
            width,
            stature: alphabet.stature.sized(size),
        }
    }

    fn shaped_row(&mut self, text: &str, size: f32, weight: FontWeight) -> Laid {
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(weight.to_cosmic());
        let mut buffer = self.empty_buffer(size);
        buffer.set_text(self.fonts(), text, &attrs, shaping_for(text), None);
        self.only_row(buffer)
    }

    fn empty_buffer(&mut self, size: f32) -> Buffer {
        let fonts = self.fonts();
        let mut buffer = Buffer::new(fonts, Metrics::new(size, line_height(size)));
        buffer.set_tab_width(fonts, TAB_WIDTH);
        buffer
    }

    /// `buffer` 里唯一的那一行：换行的字符都换成了符号（[`visible_controls`]），又没给宽度，折不出第二行。
    fn only_row(&mut self, mut buffer: Buffer) -> Laid {
        buffer.shape_until_scroll(self.fonts(), false);
        let mut rows = (buffer.lines.iter()).flat_map(|line| line.layout_opt().expect("刚排好"));
        let row = rows.next().expect("空的也有一行");
        debug_assert!(rows.next().is_none(), "一行字排成了几行");
        Laid {
            width: row.w,
            stature: Stature {
                ascent: row.max_ascent,
                descent: row.max_descent,
            },
            glyphs: row.glyphs.clone(),
        }
    }

    /// 排好一行分几段的字（搜索结果里标出匹配的那几个字）：各段自己的字体，画的时候各段自己的
    /// 颜色（[`TextLine::draw_spans`]，按段的先后给）。
    pub fn rich_line(&mut self, spans: &[(&str, FontStyle)], size: f32) -> TextLine {
        let weight = spans
            .first()
            .map_or(FontWeight::Regular, |(_, style)| style.weight);
        let monospace = spans.iter().all(|(_, style)| style.monospace);
        let spans: Vec<(Cow<'_, str>, FontStyle)> = spans
            .iter()
            .map(|(text, style)| (visible_controls(text), *style))
            .collect();
        // 每一段都简单的才用简单的排法（[`shaping_for`]）。
        let shaping = if spans.iter().all(|(text, _)| is_plain(text)) {
            Shaping::Basic
        } else {
            Shaping::Advanced
        };
        let mut buffer = self.empty_buffer(size);
        let attrs = spans
            .iter()
            .enumerate()
            .map(|(index, (text, style))| (&**text, Self::attrs(*style).metadata(index)));
        buffer.set_rich_text(self.fonts(), attrs, &Self::attrs(weight), shaping, None);
        let laid = self.only_row(buffer);
        self.text_line(laid, size, weight, monospace)
    }

    pub(crate) fn ellipsis(&mut self, size: f32, weight: FontWeight) -> Rc<TextLine> {
        if let Some(line) = self.ellipses.get(&(size.to_bits(), weight)) {
            return Rc::clone(line);
        }
        let line = Rc::new(self.line("…", size, weight));
        self.ellipses
            .insert((size.to_bits(), weight), Rc::clone(&line));
        line
    }
}

/// 字体库。头一次读系统字体要十几毫秒（问 fontconfig 装了哪些、挑哪款），在另一个线程上读，
/// 和平台连显示服务器、开窗口同时进行。
struct Fonts {
    loading: Option<std::thread::JoinHandle<FontSystem>>,
    ready: std::cell::OnceCell<FontSystem>,
}

impl Fonts {
    fn load() -> Self {
        let loading = std::thread::Builder::new()
            .name("tondo-fonts".into())
            .spawn(|| interface_fonts().font_system())
            .inspect_err(|error| tracing::warn!(%error, "reading fonts on this thread instead"))
            .ok();
        let ready = std::cell::OnceCell::new();
        if loading.is_none() {
            let _ = ready.set(interface_fonts().font_system());
        }
        Self { loading, ready }
    }

    fn get(&mut self) -> &mut FontSystem {
        if let Some(loading) = self.loading.take() {
            let fonts = loading.join().expect("读字体的线程不会出错退出");
            let _ = self.ready.set(fonts);
        }
        self.ready.get_mut().expect("读好了才走到这里")
    }
}

/// 排好的一行字，画的时候只换颜色和位置，不重新排。
pub struct TextLine {
    glyphs: Vec<LayoutGlyph>,
    width: f32,
    stature: Stature,
    height: f32,
    baseline: f32,
    size: f32,
    weight: FontWeight,
    /// 头一次画时备好。
    run: OnceCell<Arc<GlyphRun>>,
}

impl TextLine {
    pub fn width(&self) -> f32 {
        self.width
    }

    /// 每个字形从文字的第几个字节来、占多宽（物理像素）。
    pub fn advances(&self) -> impl Iterator<Item = (usize, f32)> + '_ {
        self.glyphs.iter().map(|glyph| (glyph.start, glyph.w))
    }

    /// 画出来最多伸出这一行（[`Self::height`]）多远（物理像素），见 [`LineBox::overhang`]。
    pub fn overhang(&self) -> f32 {
        self.line_box().overhang(self.stature)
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
        self.draw_whole(painter, text, (x, top), &[color]);
    }

    /// 按格子画（终端的一段 ASCII 字）：从第几个字节起的字形落在第几格，格宽 `cell`（物理像素），字形在格子里
    /// 居中。格宽是终端自己定的，等宽字体的字宽比它宽一点窄一点时，一段字照样一个字一格，不会越画越偏。
    pub fn draw_in_cells(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        (x, top): (f32, i32),
        cell: f32,
        color: Color,
    ) {
        let line = self.line_box();
        if !line.meets(painter.clip(), top, self.overhang()) {
            return;
        }
        record_row(painter, &self.glyphs, self.run(text), |_, glyph| {
            let left = x + glyph.start as f32 * cell + (cell - glyph.w) / 2.0 - glyph.x;
            Some(GlyphPaint {
                line,
                origin: (left.round() as i32, top),
                color,
            })
        });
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

    /// 宽度超过 `max_width` 时去掉中间一段换成省略号，两头留着（路径：开头和最后那一层都要看得到）。
    pub fn draw_middle_fitted(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        x: i32,
        top: i32,
        max_width: i32,
        color: Color,
    ) {
        if self.width <= max_width as f32 {
            self.draw_whole(painter, text, (x, top), &[color]);
            return;
        }
        let ellipsis = text.ellipsis(self.size, self.weight);
        let side = (max_width as f32 - ellipsis.width) / 2.0;
        let head = self.draw_until(painter, text, (x, top), &[color], side);
        ellipsis.draw(painter, text, x + head.round() as i32, top, color);
        // 尾巴紧跟着省略号，头上没放下的那半个字让给它：整行往左挪，只画省略号后面的那一截。
        let begun = head + ellipsis.width;
        let least = self.width - (max_width as f32 - begun);
        let tail = (self.glyphs.iter().map(|glyph| glyph.x))
            .filter(|left| *left >= least)
            .fold(self.width, f32::min);
        let shift = (begun - tail).round() as i32;
        let line = self.line_box();
        if !line.meets(painter.clip(), top, self.overhang()) {
            return;
        }
        let paint = GlyphPaint {
            line,
            origin: (x + shift, top),
            color,
        };
        record_row(painter, &self.glyphs, self.run(text), |_, glyph| {
            (glyph.x >= tail).then_some(paint)
        });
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
            self.draw_whole(painter, text, (x, top), colors);
            return;
        }
        let ellipsis = text.ellipsis(self.size, self.weight);
        let limit = max_width as f32 - ellipsis.width;
        let end = self.draw_until(painter, text, (x, top), colors, limit);
        let cut = (self.glyphs.iter())
            .find(|glyph| glyph.x + glyph.w > limit)
            .map_or(0, |glyph| glyph.metadata);
        let color = colors[cut.min(colors.len() - 1)];
        ellipsis.draw(painter, text, x + end.round() as i32, top, color);
    }

    /// 第 `span` 段（[`TextSystem::rich_line`]）占的左右两边；没有字形的段没有。
    pub fn span_edges(&self, span: usize) -> Option<(f32, f32)> {
        self.glyphs
            .iter()
            .filter(|glyph| glyph.metadata == span)
            .map(|glyph| (glyph.x, glyph.x + glyph.w))
            .reduce(|(left, right), (from, to)| (left.min(from), right.max(to)))
    }

    /// 画整行，颜色见 [`record_line`]。
    fn draw_whole(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        colors: &[Color],
    ) {
        let line = self.line_box();
        if line.meets(painter.clip(), origin.1, self.overhang()) {
            let run = self.run(text);
            record_line(painter, &self.glyphs, run, (line, origin), colors);
        }
    }

    /// 画到右边缘超过 `limit` 的第一个字形为止，返回画到的右边缘。颜色见 [`record_line`]。
    fn draw_until(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        origin: (i32, i32),
        colors: &[Color],
        limit: f32,
    ) -> f32 {
        let line = self.line_box();
        if !line.meets(painter.clip(), origin.1, self.overhang()) {
            return 0.0;
        }
        let cut = (self.glyphs.iter()).position(|glyph| glyph.x + glyph.w > limit);
        let shown = &self.glyphs[..cut.unwrap_or(self.glyphs.len())];
        record_line(painter, shown, self.run(text), (line, origin), colors);
        shown.last().map_or(0.0, |glyph| glyph.x + glyph.w)
    }

    #[cfg(test)]
    pub(crate) fn laid_glyphs(&self) -> &[LayoutGlyph] {
        &self.glyphs
    }

    fn run(&self, text: &mut TextSystem) -> &Arc<GlyphRun> {
        self.run.get_or_init(|| text.glyph_run(&self.glyphs))
    }

    fn line_box(&self) -> LineBox {
        LineBox {
            top: 0.0,
            baseline: self.height / 2.0 + self.baseline,
            height: self.height,
        }
    }
}

/// 排好的一行。
struct Laid {
    glyphs: Vec<LayoutGlyph>,
    width: f32,
    stature: Stature,
}

/// 一行字用到的字体在基线上面、下面各伸多高（最高的那款）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Stature {
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
}

impl Stature {
    /// 字号为 1 时的换成字号 `size` 的。
    pub(crate) fn sized(self, size: f32) -> Self {
        Self {
            ascent: self.ascent * size,
            descent: self.descent * size,
        }
    }

    pub(crate) fn or_taller(self, other: Self) -> Self {
        Self {
            ascent: self.ascent.max(other.ascent),
            descent: self.descent.max(other.descent),
        }
    }
}

/// 字形所在那一行（相对整段字的左上角）：上沿、基线、行高。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LineBox {
    pub(crate) top: f32,
    pub(crate) baseline: f32,
    pub(crate) height: f32,
}

impl LineBox {
    /// `baseline` 是基线在一行正中间往下多少（[`TextSystem::baseline`]）。
    pub(crate) fn of(run: &cosmic_text::LayoutRun<'_>, baseline: f32) -> LineBox {
        LineBox {
            top: run.line_top,
            baseline: run.line_top + run.line_height / 2.0 + baseline,
            height: run.line_height,
        }
    }

    /// 基线放低 `distance`（上下标）。
    pub(crate) fn lowered(self, distance: f32) -> LineBox {
        LineBox {
            baseline: self.baseline + distance,
            ..self
        }
    }

    /// 这么高的字体站在这一行上，最多伸出去多远。行高、基线只看界面字体（[`TextSystem::baseline`]），阿拉伯文、藏文
    /// 这些字体比它高：画的地方不多让出这么多，字母下面的点就切掉了，成了另一个字母。
    pub(crate) fn overhang(&self, stature: Stature) -> f32 {
        let baseline = self.baseline.round() - self.top;
        let below = baseline + stature.descent - self.height;
        below.max(stature.ascent - baseline).max(0.0)
    }

    /// 段落左上角在 `top` 时这一行连同伸出去的 `overhang` 和 `clip` 上下有没有交叠：没有的整行不用记。
    pub(crate) fn meets(&self, clip: Rect, top: i32, overhang: f32) -> bool {
        let top = top as f32 + self.top;
        top + self.height + overhang >= clip.y as f32 && top - overhang <= clip.bottom() as f32
    }

    /// 字形的像素最多超出这一行、超出它排好的宽多少（往大里估）。
    pub(crate) fn spread(&self) -> i32 {
        self.height.ceil() as i32
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "any_text_tests.rs"]
mod any_text_tests;
