//! 只读的文章里的折叠（`<details>`）：哪几处、各收着哪几块、现在开没开（[`Folds`]）；点标题展开、收起，三角转过去，
//! 里面的从标题底下露出来、收回去，下面的跟着让开。编辑器里总是展开的：收着的字没法改。

use tondo::TextSystem;

use super::super::document::{Block, Document, ListMarker};
use super::super::editor_motion::{Moved, Turned};
use super::super::sheet::{Piece, Shaper};
use super::{painted_tops, MarkdownView};

/// 一下子露出来的块最多当场排好这么多，再往后的等露到了再排：折叠里可以收着一整本书。
const AT_ONCE: usize = 32;

#[derive(Default)]
pub(super) struct Folds {
    /// 按先后。
    titles: Vec<Title>,
    /// 每一块收没收着；没有折叠的文章是空的。
    folded: Vec<bool>,
}

/// 一处折叠：标题是第几块，收着的到第几块为止（不含）。
#[derive(Clone, Copy)]
struct Title {
    block: usize,
    end: usize,
    open: bool,
}

impl Folds {
    pub(super) fn of(document: &Document) -> Self {
        let blocks = document.blocks();
        let mut titles: Vec<Title> = Vec::new();
        // 还没到头的那几处，外面的在前：在 `titles` 里第几个。
        let mut within: Vec<usize> = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            let depth = document.folds(index);
            for ended in within.drain(depth.min(within.len())..) {
                titles[ended].end = index;
            }
            if let Block::Text {
                marker: Some(ListMarker::Fold { open }),
                ..
            } = block
            {
                within.push(titles.len());
                titles.push(Title {
                    block: index,
                    end: blocks.len(),
                    open: *open,
                });
            }
        }
        let mut folds = Self {
            titles,
            folded: Vec::new(),
        };
        folds.fold();
        folds
    }

    /// 同一个文件重新读过（`document`）：折叠还是那么多处的，开着的还开着。
    pub(super) fn carried_on(&self, document: &Document) -> Self {
        let mut folds = Self::of(document);
        if folds.titles.len() == self.titles.len() {
            for (title, was) in folds.titles.iter_mut().zip(&self.titles) {
                title.open = was.open;
            }
            folds.fold();
        }
        folds
    }

    fn fold(&mut self) {
        let end = self.titles.iter().map(|title| title.end).max();
        self.folded.clear();
        self.folded.resize(end.unwrap_or(0), false);
        for title in self.titles.iter().filter(|title| !title.open) {
            self.folded[title.block + 1..title.end].fill(true);
        }
    }

    pub(super) fn is_folded(&self, block: usize) -> bool {
        self.folded.get(block).copied().unwrap_or(false)
    }

    /// 点了第 `block` 块那个标题。
    pub(super) fn turn(&mut self, block: usize) {
        for title in self.titles.iter_mut().filter(|title| title.block == block) {
            title.open = !title.open;
        }
        self.fold();
    }

    /// 收着第 `block` 块的都展开。
    pub(super) fn reveal(&mut self, block: usize) {
        for title in &mut self.titles {
            title.open |= (title.block + 1..title.end).contains(&block);
        }
        self.fold();
    }

    fn open(&self, block: usize) -> Option<bool> {
        let title = self
            .titles
            .binary_search_by_key(&block, |title| title.block);
        Some(self.titles[title.ok()?].open)
    }

    /// 第 `block` 块照现在的样子排好。
    pub(super) fn lay(&self, shaper: &mut Shaper<'_>, document: &Document, block: usize) -> Piece {
        let piece = Piece::rendered(shaper, &document.blocks()[block]);
        match self.open(block) {
            Some(open) => piece.turned(open),
            None => piece,
        }
    }
}

impl<S: 'static> MarkdownView<S> {
    /// 排好的跟上折叠（点了标题、搜索到了收着的字）：收起来的不占地方，露出来的排好。`held` 是停在窗口里不动的那块，
    /// 没有的话是看着的那块。
    pub(super) fn follow_folds(&mut self, text: &mut TextSystem, held: Option<usize>) {
        let (Some((form, sheet)), folds) = (&mut self.sheet, &self.folds) else {
            return;
        };
        let turning: Vec<Title> = (folds.titles.iter())
            .filter(|title| {
                let shown = sheet.piece(title.block).opened();
                shown.is_some_and(|open| open != title.open)
            })
            .copied()
            .collect();
        let turns = |block: usize| turning.iter().any(|title| title.block == block);
        let changed: Vec<usize> = (0..folds.folded.len())
            .filter(|block| {
                sheet.piece(*block).is_folded() != folds.is_folded(*block) || turns(*block)
            })
            .collect();
        if changed.is_empty() {
            return;
        }
        let was = painted_tops(sheet, &self.motion);
        let title_tops: Vec<f32> = (turning.iter())
            .map(|title| sheet.top_of(title.block))
            .collect();
        let held = match held {
            Some(block) => (block, sheet.top_of(block)),
            None => sheet.held().expect("有块要换，就不是空的"),
        };
        let form = *form;
        let mut shaper = Shaper::new(text, &self.pictures, form);
        let document = &self.document;
        let mut laid = 0;
        let gone = sheet.swap(&changed, &mut |block| {
            laid += usize::from(!folds.is_folded(block));
            match (folds.is_folded(block), laid <= AT_ONCE) {
                (true, _) => Piece::folded(),
                (false, true) => folds.lay(&mut shaper, document, block),
                (false, false) => Piece::guess(&form, &document.blocks()[block]),
            }
        });
        let mut gone: Vec<Option<Piece>> = gone.into_iter().map(Some).collect();
        let turned = (turning.iter().zip(title_tops))
            .map(|(title, top)| {
                let within = |block: usize| (title.block + 1..title.end).contains(&block);
                let pieces = (changed.iter().zip(&mut gone))
                    .filter(|(block, _)| !title.open && within(**block))
                    .filter_map(|(_, piece)| piece.take_if(|piece| piece.is_laid()))
                    .collect::<Vec<_>>();
                Turned {
                    title: title.block,
                    end: title.end,
                    open: title.open,
                    gone: (!pieces.is_empty()).then(|| (sheet.aside(pieces), top)),
                }
            })
            .collect();
        let distance = sheet.hold(held);
        self.motion.carry(distance);
        let was = (was.into_iter().enumerate())
            .map(|(block, top)| {
                // 刚露出来的就在排好的地方，不从标题那里滑过来。
                let stayed = changed.binary_search(&block).is_err() || turns(block);
                stayed.then_some(top + distance)
            })
            .collect();
        let moved = Moved {
            was,
            turned,
            ..Moved::default()
        };
        self.motion.start(sheet, moved);
        self.settle_height();
    }
}
