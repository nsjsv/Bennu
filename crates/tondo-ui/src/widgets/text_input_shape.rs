//! 输入框里的字怎么排、摆在哪：一行、折着行还是多行，离框多远，多宽多高，窗口里的点对着第几个字。

use tondo::{DisplayedText, FontWeight, Paragraph, Rect, TextSystem};

use super::motion::CaretBox;
use super::{TextInput, CARET, HEIGHT, ICON, ICON_GAP};
use crate::units::Align;

/// 字离框的左右边、上下边多远（逻辑像素）。原地改名的贴得近：框要盖住原来的名字，又不挡旁边的。
pub(super) const PADDING: (f32, f32) = (14.0, 10.0);
pub(crate) const FOLDED_PADDING: (f32, f32) = (8.0, 4.0);
/// 折着行的框最窄多宽（逻辑像素）。
const FOLDED_LEAST: f32 = 176.0;
/// 折着行的、多行的最多露几行，再多就在框里滚。
const MOST_ROWS: f32 = 8.0;

/// 一行还是多行。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Lines {
    /// 不折行，太长了横着挪；回车是提交。
    Single,
    /// 值是一行（回车是提交，打不进换行），框跟着字变宽，到 `most`（逻辑像素）宽才折行；行太多了竖着挪。字比最窄的框
    /// 还窄时按 `align` 摆。
    Folded { most: f32, align: Align },
    /// 按宽度折行，至少 `rows` 行高，内容多了跟着长高，长到 [`MOST_ROWS`] 行就在框里滚；回车是换行。
    Multi { rows: u32 },
}

impl Lines {
    /// 照 `wrap` 折行排好 `shown`。框跟着字变宽的，字也收到这么宽。
    pub(super) fn shape(
        self,
        text: &mut TextSystem,
        shown: &str,
        size: f32,
        wrap: Option<f32>,
    ) -> Paragraph {
        let mut paragraph = text.paragraph(shown, size, FontWeight::Regular, wrap);
        match self {
            Lines::Folded { .. } => paragraph.hug(),
            Lines::Single | Lines::Multi { .. } => {}
        }
        paragraph
    }

    /// 照 [`Self::shape`] 排好的 `paragraph` 换成 `shown`，字号、折行宽照旧。
    pub(super) fn retype(
        self,
        paragraph: &mut Paragraph,
        text: &mut TextSystem,
        shown: &str,
        size: f32,
        wrap: Option<f32>,
    ) {
        match self {
            // 值是一行的，改了就是整行重排；折着行的还收过宽（[`Paragraph::hug`]），要从原来的宽度重新折。
            Lines::Single | Lines::Folded { .. } => {
                *paragraph = self.shape(text, shown, size, wrap);
            }
            Lines::Multi { .. } => paragraph.retype(text, shown),
        }
    }

    /// 字离框的左右边、上下边多远（逻辑像素）。单行的竖着居中。
    pub(super) fn padding(self) -> (f32, f32) {
        match self {
            Lines::Single => (PADDING.0, 0.0),
            Lines::Folded { .. } => FOLDED_PADDING,
            Lines::Multi { .. } => PADDING,
        }
    }

    /// 露不下时字往哪边挪：单行往左，折着行的往上。多行的有滚动条，挪多少归 `scroller` 管，不在这里。
    pub(super) fn scrolls(self) -> (i32, i32) {
        match self {
            Lines::Single => (1, 0),
            Lines::Folded { .. } => (0, 1),
            Lines::Multi { .. } => (0, 0),
        }
    }
}

/// 排好的显示内容（文字中间插着正在拼的），以及排它们时的字号、缩放、折行宽度。
pub(super) struct Shaped {
    pub(super) size: f32,
    pub(super) scale: f32,
    pub(super) wrap: Option<f32>,
    pub(super) text: Paragraph,
    pub(super) placeholder: Paragraph,
    pub(super) empty: bool,
    /// 光标、拼写、选中在显示内容里的字节位置。
    pub(super) cursor: usize,
    pub(super) preedit: Option<std::ops::Range<usize>>,
    pub(super) selection: Option<std::ops::Range<usize>>,
    /// 放字那一块多宽、光标多宽（物理像素）：单行太长时按它们算往左挪多少，光标总在看得见的地方。
    pub(super) room: f32,
    pub(super) caret_width: f32,
}

impl Shaped {
    /// 光标、选中、拼写换成 `shown` 里的。
    pub(super) fn follow(&mut self, shown: DisplayedText) {
        self.cursor = shown.cursor;
        self.preedit = shown.preedit;
        self.selection = shown.selection;
    }

    /// 整个框该多高：单行固定，多行装得下所有行，至少 `rows` 行，最多 [`MOST_ROWS`] 行。
    pub(super) fn height(&self, lines: Lines) -> f32 {
        match lines {
            Lines::Single => HEIGHT * self.scale,
            Lines::Multi { rows } => {
                let most = MOST_ROWS.max(rows as f32) * self.text.line_height();
                self.whole_height(lines)
                    .min(most + 2.0 * PADDING.1 * self.scale)
            }
            Lines::Folded { .. } => {
                self.shown_height() + (2.0 * FOLDED_PADDING.1 * self.scale).round()
            }
        }
    }

    /// 多行框的字全露出来要多高，不到 `rows` 行的按 `rows` 行；别的就是框那么高。
    pub(super) fn whole_height(&self, lines: Lines) -> f32 {
        let Lines::Multi { rows } = lines else {
            return self.height(lines);
        };
        let least = rows as f32 * self.text.line_height();
        self.text.height().max(least) + 2.0 * PADDING.1 * self.scale
    }

    /// 翻一页挪几行：露着几行就几行，留一行接得上。
    pub(super) fn page_rows(&self, lines: Lines) -> i32 {
        let padding = 2.0 * lines.padding().1 * self.scale;
        let shown = (self.height(lines) - padding) / self.text.line_height();
        (shown.round() as i32 - 1).max(1)
    }

    /// 折着行的露得出多高的字。
    fn shown_height(&self) -> f32 {
        self.text.height().min(MOST_ROWS * self.text.line_height())
    }

    /// 折着行的字连末尾的光标、两边的留白多宽。
    pub(super) fn width(&self) -> f32 {
        let text = self.text.width().max(self.placeholder.width()).ceil() + self.caret_width;
        text + 2.0 * (FOLDED_PADDING.0 * self.scale).round()
    }

    /// 光标要露在看得见的地方，字往左（折着行的往上）挪多少；现在挪了 `now`，够用就不动。
    pub(super) fn scroll(&self, lines: Lines, now: f32) -> f32 {
        let caret = self.text.caret(self.cursor);
        let (at, caret_length, whole, room) = match lines {
            Lines::Single => (
                caret.x.round(),
                self.caret_width,
                self.text.width(),
                self.room,
            ),
            Lines::Folded { .. } => (
                caret.top.round(),
                caret.height,
                self.text.height() - caret.height,
                self.shown_height(),
            ),
            Lines::Multi { .. } => return 0.0,
        };
        // 光标跑到后面外面就挪到刚好露出来，跑到前面外面就挪到刚好在最前；字比框短了就不挪，删到后面没字时字的
        // 末尾贴着边，框里不空出一截。
        now.max(at - room + caret_length)
            .min(at)
            .min((whole + caret_length - room).max(0.0))
            .max(0.0)
            .round()
    }
}

impl<S: 'static> TextInput<S> {
    /// 放字的那一块（物理像素）。
    pub(super) fn inner(&self, bounds: Rect, scale: f32) -> Rect {
        let px = |logical: f32| (logical * scale).round() as i32;
        let vertical = px(self.lines.padding().1);
        Rect::from_edges(
            bounds.x + self.text_left(scale),
            bounds.y + vertical,
            bounds.right() - px(self.text_right()),
            bounds.bottom() - vertical,
        )
    }

    /// 字离框的左边多远（物理像素）：有图标时让过图标。
    pub(super) fn text_left(&self, scale: f32) -> i32 {
        let logical = match self.icon {
            Some(_) => self.lines.padding().0 + ICON + ICON_GAP,
            None => self.lines.padding().0,
        };
        (logical * scale).round() as i32
    }

    /// 字的左上角离框的左上角多远（单行还没往左挪）：单行按排版给的高竖着居中，多行从上边的留白下面开始，滚了多少就
    /// 往上多少。
    /// 只看排版，不看框被摆在哪：框落在小数像素上、对齐到整像素时高差一点，字也不跟着挪，只重画光标那一小块时
    /// 才算得准。
    fn text_offset(&self, shaped: &Shaped) -> (i32, i32) {
        let spare = match self.lines {
            Lines::Folded { align, .. } => {
                let text = self.motion.text_width();
                align.offset(self.folded_width(shaped.scale), text).round() as i32
            }
            Lines::Single | Lines::Multi { .. } => 0,
        };
        let top = match self.lines {
            Lines::Single => ((self.height - shaped.text.line_height()) / 2.0).round() as i32,
            Lines::Folded { .. } => (FOLDED_PADDING.1 * shaped.scale).round() as i32,
            Lines::Multi { .. } => {
                (PADDING.1 * shaped.scale).round() as i32 - self.scroller.pixel_offset() as i32
            }
        };
        (self.text_left(shaped.scale) + spare, top)
    }

    /// 折着行的框这一刻多宽（物理像素）：跟着字，太窄了不好点。
    pub(super) fn folded_width(&self, scale: f32) -> f32 {
        self.motion.text_width().max((FOLDED_LEAST * scale).round())
    }

    /// 字往 [`Lines::scrolls`] 那边挪了 `scroll` 时，左上角在哪（窗口里，物理像素）。
    pub(super) fn text_origin(&self, bounds: Rect, shaped: &Shaped, scroll: f32) -> (i32, i32) {
        let (left, top) = self.text_offset(shaped);
        let (along, down) = self.lines.scrolls();
        let scroll = scroll.round() as i32;
        (
            bounds.x + left - along * scroll,
            bounds.y + top - down * scroll,
        )
    }

    /// 光标那一道竖线按什么画：字的左上角离框多远，多宽多高。
    pub(super) fn caret_box(&self, shaped: &Shaped) -> CaretBox {
        CaretBox {
            origin: self.text_offset(shaped),
            scrolls: self.lines.scrolls(),
            width: (CARET * shaped.scale).round().max(1.0),
            height: shaped.text.caret(shaped.cursor).height.round(),
        }
    }

    /// 窗口里 `(x, y)` 对着显示内容的第几个字节（按正画着的位置，横着滚到一半也对得上）。
    pub(super) fn hit(&self, bounds: Rect, x: f64, y: f64) -> Option<usize> {
        let shaped = self.shaped.as_ref()?;
        let (left, top) = self.text_origin(bounds, shaped, self.motion.scroll());
        Some(
            shaped
                .text
                .hit(x as f32 - left as f32, y as f32 - top as f32),
        )
    }
}
