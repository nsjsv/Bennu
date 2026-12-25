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
mod editor_motion;
mod editor_pieces;
mod editor_rules;
mod grid;
mod segments;
mod sheet;
mod styles;
mod view;

use std::sync::Arc;

pub use document::{
    Block, CodeLine, Document, Inline, InlineStyle, ListMarker, SourceSpan, Splice, TextKind, Unit,
};
pub use draft::Draft;
pub use editor::MarkdownEditor;
#[cfg(test)]
pub(crate) use editor_motion::MotionProbe;

pub use view::{Mark, MarkdownView, Marks};

/// 画一篇解析好的 Markdown，横着占满给的宽，竖着多长都行（放进滚动区里）。只在换了一篇（不是同一个 `Arc`）时
/// 重新排：应用状态别的地方变了，这里什么都不做。
pub fn markdown(document: Arc<Document>) -> MarkdownView {
    MarkdownView::new(document, None)
}

/// 同 [`markdown`]，`marks` 里的几处垫上底色，当前那处换了时滚到看得见。
pub fn marked_markdown(document: Arc<Document>, marks: Marks) -> MarkdownView {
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
        .downcast_ref::<MarkdownView>()
        .map(MarkdownView::selected_text)
}

/// 测试用：`widget` 是 Markdown 的话，它选中底色两头现在在哪、要到哪。
#[cfg(test)]
pub(crate) fn selection_edges<S: 'static>(
    widget: &dyn crate::Widget<S>,
) -> Option<Option<[(f32, f32); 2]>> {
    widget
        .as_any()
        .downcast_ref::<MarkdownView>()
        .map(MarkdownView::selection_edges)
}

/// 测试用：`widget` 是 Markdown、Markdown 编辑器的话，排好的有几块。
#[cfg(test)]
pub(crate) fn laid_blocks<S: 'static>(widget: &dyn crate::Widget<S>) -> Option<usize> {
    let any = widget.as_any();
    let view = any
        .downcast_ref::<MarkdownView>()
        .map(MarkdownView::laid_blocks);
    view.or_else(|| {
        any.downcast_ref::<MarkdownEditor<S>>()
            .map(MarkdownEditor::laid_blocks)
    })
}
