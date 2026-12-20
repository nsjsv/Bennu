//! Markdown 渲染模式的画法：借用文档里解析好的内容（[`tondo_ui::markdown::Document`]），按字号缩放排版，
//! 行内格式、代码块高亮、真表格、搜索匹配的底色都用富文本段画。每块包一层带 id 的容器，
//! 搜索跳到某一块时按 id 找到它滚过去。


use crate::task::Task;



/// 把第 `block` 块滚进视口：已经看得见就不动，否则放到视口约三分之一高处。
pub(crate) fn reveal_markdown_block<T: Send + 'static>(block: usize) -> Task<T> {
    Task::request(crate::task::PreviewRequest::RevealMarkdownBlock(block))
}

#[cfg(test)]
#[path = "markdown_preview_tests.rs"]
mod tests;
