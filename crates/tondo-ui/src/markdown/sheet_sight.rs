//! 长文章只排露出来的那些块：没排的（[`Piece::guess`]）按字数估的高占着地方，露出来了才排；排过又离得远了的把字丢掉，
//! 留着量过的高。露着的那一截上面有块排出来和估的不一样高，整篇跟着挪，交回看着的内容挪了多少，外面的滚动区跟着
//! 挪，看着的不动。

use std::ops::Range;

use tondo::Rect;

use super::super::document::{Block, TextKind};
use super::super::grid::CELL_PADDING;
use super::super::styles::heading_size;
use super::{
    space_above, Body, Content, Form, Piece, Sheet, CODE_LABEL_GAP, CODE_PADDING, INDENT,
    QUOTE_BAR, QUOTE_GAP,
};
use crate::theme::TextSize;

/// 露着的那一截上下各多排这么远（逻辑像素）：点在块和块之间的空白里，离得近的那一块也是排好的。
const MARGIN: f32 = 60.0;
/// 又排了这么多块就看一遍，离得远的丢掉。
const FOLD_AFTER: usize = 256;
/// 露着的那一截、马上要滚到的那一块上下各留几屏不丢，滚过去的路上看得见的先排好。
const NEAR: f32 = 2.0;
/// 估高时一个字节算几个字宽：西文一个字母一个字节、半个字宽，汉字三个字节、一个字宽。
const EM_PER_BYTE: f32 = 0.45;

/// 露着的是哪一截，和排了多少。
#[derive(Default)]
pub(super) struct Sight {
    /// 上次露着的那一截（上沿、下沿）。
    shown: Range<f32>,
    /// 露着的那一截以外动过以后，看着的该停在哪：第几块的上沿离露着的那一截的上沿多远。
    pinned: Option<(usize, f32)>,
    /// 上次丢掉离得远的以后又排了几块。
    laid: usize,
}

impl Sheet {
    /// 换了排法，每一块还是那一块：看着的还停在 `old` 里那样。
    pub(crate) fn stay_as(&mut self, old: &Sheet) {
        if !old.pieces.is_empty() {
            let steady = old.steady(&old.sight.shown);
            self.sight.pinned = Some(old.sight.pinned.unwrap_or(steady));
        }
        self.sight.shown = old.sight.shown.clone();
    }

    /// 头一回排：第 `block` 块的上沿停在离露着的那一截的上沿 `offset` 远的地方（跟着字放大的逻辑像素）。
    pub(crate) fn stay_at(&mut self, (block, offset): (usize, f32)) {
        self.sight.pinned = Some((block, offset * self.scale));
    }

    /// 看着的是第几块、它的上沿离露着的那一截的上沿多远（和 [`Self::stay_at`] 一样算）；一块都没有时没有。
    pub(crate) fn place(&self) -> Option<(usize, f32)> {
        let (block, offset) = (!self.pieces.is_empty()).then(|| self.steady(&self.sight.shown))?;
        Some((block, offset / self.scale))
    }

    /// 看着的是哪一块（从头露着的头一块：上面只露了一截的那块变高，往上长）、它的上沿在哪：换掉几块之前问，换完交给
    /// [`Self::hold`]。
    pub(crate) fn held(&self) -> Option<(usize, f32)> {
        let shown = &self.sight.shown;
        let (steady, _) = (!self.pieces.is_empty()).then(|| self.steady(shown))?;
        let whole = self.blocks_in(shown).find(|block| {
            let piece = &self.pieces[*block];
            piece.is_laid() && piece.top >= shown.start
        });
        let block = whole.unwrap_or(steady);
        Some((block, self.pieces[block].top))
    }

    /// 换掉几块以后，看着的那块（`held`）还停在露着的那一截里原来的地方：返回它挪了多远，外面的滚动区跟着挪
    /// （[`Self::unfold`]）。
    pub(crate) fn hold(&mut self, (block, top): (usize, f32)) -> f32 {
        let offset = top - self.sight.shown.start;
        self.sight.pinned.get_or_insert((block, offset));
        self.pieces[block].top - top
    }

    /// 第 `block` 块滚到最上面时露着的那一截：左上角在 `corner`（整篇的左上角在窗口里哪里）。
    pub(crate) fn page_from(&self, block: usize, corner: (i32, i32), margin: f32) -> Rect {
        let room = self.sight.shown.end - self.sight.shown.start - 2.0 * margin;
        let top = corner.1 + self.top_of(block).round() as i32;
        Rect::new(corner.0, top, 1, room.max(1.0) as i32)
    }

    /// `y` 夹进露着的那一截里：指针拖到了外面，选到露着的头一排、末一排为止。
    pub(crate) fn in_sight(&self, y: f32) -> f32 {
        y.min(self.sight.shown.end).max(self.sight.shown.start)
    }

    /// 露着的那一截到了 `shown`：里面没排的排好（`lay` 排第几块）。`goal` 是马上要滚到的那一块（光标、搜索到的那处），
    /// 不在露着的里面就把它上下 [`NEAR`] 屏先排好：要滚到哪算得准，滑过去的路上不再变。排了就返回看着的内容往下挪了
    /// 多少，都排好了的是 `None`。
    pub(crate) fn unfold(
        &mut self,
        shown: Range<f32>,
        goal: Option<usize>,
        lay: &mut impl FnMut(usize) -> Piece,
    ) -> Option<f32> {
        self.sight
            .pinned
            .take_if(|(block, _)| *block >= self.pieces.len());
        if self.pieces.is_empty() {
            return None;
        }
        let room = (shown.end - shown.start).max(0.0);
        if self.sight.laid > FOLD_AFTER {
            self.fold(&shown, goal, room * NEAR);
        }
        let before = shown.start;
        // 钉住的照钉住时那样停；没钉的照现在这样。
        let mut moved = self.sight.pinned.is_some();
        let (block, offset) = self
            .sight
            .pinned
            .take()
            .unwrap_or_else(|| self.steady(&shown));
        if let Some(goal) = goal.filter(|goal| !self.blocks_in(&shown).contains(goal)) {
            moved |= self.lay_around(goal, room * NEAR, lay);
        }
        let margin = MARGIN * self.scale;
        let mut top = self.pieces[block].top - offset;
        while self.lay_in(top - margin..top + room + margin, lay) {
            moved = true;
            top = self.pieces[block].top - offset;
        }
        self.sight.shown = top..top + room;
        moved.then_some(top - before)
    }

    /// 第 `block` 块上下各 `reach` 这么远先排好（键盘要挪过去）；动过了返回真，看着的停在哪下次 [`Self::unfold`] 对。
    pub(crate) fn unfold_around(
        &mut self,
        block: usize,
        reach: f32,
        lay: &mut impl FnMut(usize) -> Piece,
    ) -> bool {
        let steady = self.steady(&self.sight.shown);
        let laid = self.lay_around(block, reach, lay);
        if laid {
            self.sight.pinned.get_or_insert(steady);
        }
        laid
    }

    fn lay_around(
        &mut self,
        block: usize,
        reach: f32,
        lay: &mut impl FnMut(usize) -> Piece,
    ) -> bool {
        let mut laid = false;
        loop {
            let (top, bottom) = (self.pieces[block].top, self.pieces[block].bottom());
            if !self.lay_in(top - reach..bottom + reach, lay) {
                return laid;
            }
            laid = true;
        }
    }

    /// `area` 里没排的排好，排了返回真（后面的跟着挪了，`area` 里可能又有没排的）。
    fn lay_in(&mut self, area: Range<f32>, lay: &mut impl FnMut(usize) -> Piece) -> bool {
        let blocks = self.blocks_in(&area);
        let waits = |piece: &Piece| matches!(piece.content, Content::Waiting);
        let Some(first) = blocks.clone().find(|block| waits(&self.pieces[*block])) else {
            return false;
        };
        for block in first..blocks.end {
            if waits(&self.pieces[block]) {
                self.pieces[block] = lay(block);
                self.sight.laid += 1;
            }
        }
        self.stack(first);
        true
    }

    /// 排好的有几块（测试看）。
    #[cfg(test)]
    pub(crate) fn laid(&self) -> usize {
        self.pieces.iter().filter(|piece| piece.is_laid()).count()
    }

    /// 和 `area` 上下相交的块。只是挨着的不算：照着它停住的话，它变了高，露着的全跟着挪。
    pub(super) fn blocks_in(&self, area: &Range<f32>) -> Range<usize> {
        let first = (self.pieces).partition_point(|piece| piece.bottom() <= area.start);
        let last = (self.pieces).partition_point(|piece| piece.top < area.end);
        first..last.max(first)
    }

    /// 露着的是 `shown` 时照着哪一块停住：里面排好了的头一块（它上面没排的露了一截，排出来多高都往上长），都没排就是
    /// 头一块。
    fn steady(&self, shown: &Range<f32>) -> (usize, f32) {
        let mut blocks = self.blocks_in(shown);
        let first = blocks.start.min(self.pieces.len() - 1);
        let block = blocks
            .find(|block| self.pieces[*block].is_laid())
            .unwrap_or(first);
        (block, self.pieces[block].top - shown.start)
    }

    /// 离露着的、马上要滚到的都超过 `reach` 的，把排好的字丢掉，留着量过的高。
    fn fold(&mut self, shown: &Range<f32>, goal: Option<usize>, reach: f32) {
        let kept = [
            Some(shown.clone()),
            goal.map(|goal| self.pieces[goal].top..self.pieces[goal].bottom()),
        ]
        .map(|area| {
            area.map_or(0..0, |area| {
                self.blocks_in(&(area.start - reach..area.end + reach))
            })
        });
        for (block, piece) in self.pieces.iter_mut().enumerate() {
            if piece.is_laid() && !kept.iter().any(|kept| kept.contains(&block)) {
                piece.content = Content::Waiting;
            }
        }
        self.sight.laid = 0;
    }
}

impl Piece {
    fn bottom(&self) -> f32 {
        self.top + self.height
    }

    fn blank(height: f32, space: f32) -> Self {
        Self {
            top: 0.0,
            height: height.ceil(),
            space,
            content: Content::Waiting,
        }
    }

    /// 还没排的一块：按字数、行数估多高。
    pub(crate) fn guess(form: &Form, block: &Block) -> Self {
        let px = |logical: f32| (logical * form.scale).round();
        let height = match block {
            Block::Text { kind, content, .. } => {
                let (size, left) = match kind {
                    TextKind::Heading(level) => (heading_size(*level), 0.0),
                    TextKind::Paragraph => (TextSize::Body, 0.0),
                    TextKind::ListItem { depth, .. } => {
                        (TextSize::Body, (*depth + 1) as f32 * INDENT)
                    }
                    TextKind::Quote { depth } => (
                        TextSize::Body,
                        depth.saturating_sub(1) as f32 * INDENT + QUOTE_BAR + QUOTE_GAP,
                    ),
                };
                form.lines_of(content.inline.text.len(), size, form.width - px(left))
                    * form.line(size)
            }
            Block::Code {
                language, lines, ..
            } => {
                let label = language
                    .as_ref()
                    .map_or(0.0, |_| form.line(TextSize::Caption) + px(CODE_LABEL_GAP));
                2.0 * px(CODE_PADDING)
                    + label
                    + lines.len().max(1) as f32 * form.line(TextSize::Caption)
            }
            Block::Table { rows, .. } => {
                (rows.len() + 1) as f32 * (form.line(TextSize::Body) + 2.0 * px(CELL_PADDING.1))
            }
            // 分隔线没有字，不用估。
            Block::Rule => {
                return Self::new(px(1.0).max(1.0), 0.0, Body::Rule);
            }
        };
        Self::blank(height, space_above(form, block))
    }

    /// 还没排的单独显示的一行原文，`len` 个字节。
    pub(crate) fn guess_line(form: &Form, len: usize) -> Self {
        let lines = form.lines_of(len, TextSize::Body, form.width);
        Self::blank(lines * form.line(TextSize::Body), 0.0)
    }
}

impl Form {
    fn line(&self, size: TextSize) -> f32 {
        tondo::line_height(self.sizes.of(size) * self.scale)
    }

    /// `len` 个字节的字按宽 `width` 大约折成几行。
    fn lines_of(&self, len: usize, size: TextSize, width: f32) -> f32 {
        let em = self.sizes.of(size) * self.scale;
        (len as f32 * EM_PER_BYTE * em / width.max(em))
            .ceil()
            .max(1.0)
    }
}
