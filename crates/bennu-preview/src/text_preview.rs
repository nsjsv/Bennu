//! 文本预览的格式与渲染模式；文档本身是按需读取的窗口模型（`text_document`）。

pub use crate::text_document::TextPreviewDocument;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextPreviewFormat {
    Plain,
    Markdown,
    /// CSV、TSV：能按表格看，也能看原文。
    Delimited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderedPreviewMode {
    Rendered,
    Raw,
}

/// 渲染/原文切换行的样子：能切换（当前选中哪个），或文件太大只能看原文。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderedModeChoice {
    Switchable(RenderedPreviewMode),
    RawOnly,
}

impl RenderedModeChoice {
    pub fn for_document(document: &TextPreviewDocument) -> Self {
        if document.has_rendered_form() {
            Self::Switchable(document.rendered_preview_mode())
        } else {
            Self::RawOnly
        }
    }
}
