//! Markdown：解析（[`Document`]，应用在后台解析一次留着）和画法（[`markdown`]）。
//!
//! 整篇排在一张纸上（`Sheet`）：段落、标题、列表项、引用是一段段分截的字（行内格式是分截的样子），代码块按语言
//! 高亮、垫一层底，表格按列对齐、放不下时格子里折行。能跨块选字、复制。

mod collect;
mod document;
mod draft;
mod editor;
mod editor_drag;
mod editor_input;
mod editor_links;
mod editor_motion;
mod editor_pieces;
mod editor_rules;
mod editor_tab;
mod grid;
mod insets;
mod links;
mod pictures;
mod pointing;
mod segments;
mod sheet;
mod styles;
mod view;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub use document::{
    Block, CodeLine, Document, Inline, InlineLink, InlinePicture, InlineStyle, ListMarker, Side,
    SourceSpan, Splice, TextKind, Unit,
};
pub use draft::{Draft, ParsedSource};
pub use editor::{MarkdownEditor, Marked};
#[cfg(test)]
pub(crate) use editor_motion::MotionProbe;

pub use pictures::{on_the_web, PictureAnswer, PictureWanted, Pictures};
pub use view::{Mark, MarkdownView, Marks};

/// 点了文章里的链接做什么：给出它通到哪（照文章里写的）。通到这篇里标题的自己跳过去，不问应用。
type LinkAction<S> = Rc<dyn Fn(&mut S, &str)>;

/// 一篇文章看到了哪：记着露出来的头一块，和它离滚动区的上沿多远。只读的（[`MarkdownView::place`]）和编辑器
/// （[`MarkdownEditor::place`]）拿着同一个，换着看时停在同一处。
#[derive(Clone, Debug, Default)]
pub struct ReadingPlace(Rc<Cell<Option<(usize, f32)>>>);

impl ReadingPlace {
    /// 上沿露着的头一块是第几块：看着的那块只露了后半截，就是它下面那块。
    fn block(&self) -> usize {
        self.get()
            .map_or(0, |(block, offset)| block + usize::from(offset < 0.0))
    }

    /// 同一处，只是露着的那一截往上长了 `distance`（上面的一条没了）：字还停在窗口里原来的地方。`distance` 按 1 倍的
    /// 字算（文章放大到几倍就除以几）。这一份和原来那份各记各的。
    pub fn lowered(&self, distance: f32) -> Self {
        let place = self.get().map(|(block, offset)| (block, offset + distance));
        Self(Rc::new(Cell::new(place)))
    }

    fn seen(&self, place: (usize, f32)) {
        self.0.set(Some(place));
    }

    fn get(&self) -> Option<(usize, f32)> {
        self.0.get()
    }
}

/// 画一篇解析好的 Markdown，横着占满给的宽，竖着多长都行（放进滚动区里）。只在换了一篇（不是同一个 `Arc`）时
/// 重新排：应用状态别的地方变了，这里什么都不做。
pub fn markdown<S: 'static>(document: Arc<Document>) -> MarkdownView<S> {
    MarkdownView::new(document, None)
}

/// 同 [`markdown`]，`marks` 里的几处垫上底色，当前那处换了时滚到看得见。
pub fn marked_markdown<S: 'static>(document: Arc<Document>, marks: Marks) -> MarkdownView<S> {
    MarkdownView::new(document, Some(marks))
}

/// 编辑一篇 Markdown，所见即所得：光标所在那块照原文显示（符号淡、别的照格式），别的块显示渲染好的样子。横着占满
/// 给的宽，竖着多长都行（放进滚动区里）。编辑器就地改 `draft`，改了以后叫 [`MarkdownEditor::on_edit`]；应用存的时候
/// 取 [`Draft::text`]。
pub fn markdown_editor<S: 'static>(draft: &Draft) -> MarkdownEditor<S> {
    editor::editor(draft)
}

/// 测试用：`widget` 是 Markdown 的话，它选中的字。
#[cfg(test)]
pub(crate) fn selected_text<S: 'static>(widget: &dyn crate::Widget<S>) -> Option<String> {
    widget
        .as_any()
        .downcast_ref::<MarkdownView<S>>()
        .map(MarkdownView::selected_text)
}

/// 测试用：`widget` 是 Markdown 的话，它选中底色两头现在在哪、要到哪。
#[cfg(test)]
pub(crate) fn selection_edges<S: 'static>(
    widget: &dyn crate::Widget<S>,
) -> Option<Option<[(f32, f32); 2]>> {
    widget
        .as_any()
        .downcast_ref::<MarkdownView<S>>()
        .map(MarkdownView::selection_edges)
}

/// 测试用：`widget` 是 Markdown、Markdown 编辑器的话，排好的有几块。
#[cfg(test)]
pub(crate) fn laid_blocks<S: 'static>(widget: &dyn crate::Widget<S>) -> Option<usize> {
    let any = widget.as_any();
    let view = any
        .downcast_ref::<MarkdownView<S>>()
        .map(MarkdownView::laid_blocks);
    view.or_else(|| {
        any.downcast_ref::<MarkdownEditor<S>>()
            .map(MarkdownEditor::laid_blocks)
    })
}
