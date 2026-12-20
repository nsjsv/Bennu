//! 文本预览的格式与渲染模式；文档本身是按需读取的窗口模型（`text_document`）。

pub use crate::text_document::TextPreviewDocument;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextPreviewFormat {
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

