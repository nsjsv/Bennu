//! 文档要后台读什么、读回来什么。

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::highlight::{HighlightStart, HighlightedRows};
use super::index::{IndexCursor, IndexProgress, LineSeek};
use super::open::{FileChange, FileStamp, RowBatch, TextJump, TextOpened};
use super::rows::{LineCountAt, RowStart, TextPosition};
use super::search_scan::{
    CountProgress, SearchCheckpoint, SearchDirection, SearchMatcher, TextMatch,
};
use super::ClipboardTarget;
use crate::article_pictures::PictureLoaded;

/// 后台读取的回复；内容只有引擎和文档看得懂。
#[derive(Debug, Clone)]
pub struct TextReadReply(pub(crate) TextReadReplyKind);

#[derive(Debug, Clone)]
pub(crate) enum TextReadReplyKind {
    Rows {
        generation: u64,
        request: RowsRequest,
        outcome: Result<RowBatch, String>,
    },
    Number {
        generation: u64,
        line_start: u64,
        outcome: Result<u64, String>,
    },
    Index(IndexProgress),
    FileChecked(Result<(FileChange, Option<FileStamp>), String>),
    Selection {
        target: ClipboardTarget,
        outcome: Result<String, String>,
    },
    HighlightLanguage(Option<tondo_ui::highlight::HighlightLanguage>),
    HighlightRows(HighlightedRows),
    SearchCounted {
        generation: u64,
        progress: CountProgress,
    },
    SearchFound {
        generation: u64,
        outcome: Result<Option<TextMatch>, String>,
    },
    SearchOrdinal {
        generation: u64,
        at: TextMatch,
        outcome: Result<u64, String>,
    },
    LineStart {
        line: u64,
        outcome: Result<u64, String>,
    },
    Reopened(Result<Arc<TextOpened>, String>),
    /// 文章里的一张图。
    Picture(PictureLoaded),
}

/// 文档要的后台读取。
#[derive(Debug)]
pub(crate) enum TextRead {
    Rows {
        generation: u64,
        request: RowsRequest,
    },
    /// 窗口第一行（一个原始行的行首）的行号。
    Number {
        generation: u64,
        line_start: u64,
        known: LineCountAt,
    },
    Count {
        start: IndexCursor,
        first_checkpoint: usize,
        len: u64,
        cancel: CancellationToken,
    },
    /// 启动这个文档的高亮线程。
    Highlight(HighlightStart),
    /// 等高亮线程给这些行上色的回复（被更新的请求替换时取消）。
    HighlightRows(futures::channel::oneshot::Receiver<HighlightedRows>),
    /// 从检查点 `start` 往后数匹配。
    SearchCount {
        generation: u64,
        matcher: SearchMatcher,
        start: SearchCheckpoint,
        cancel: CancellationToken,
    },
    /// 从 `from`（所在原始行行首 `line_start`）往后/往前找下一个匹配。
    SearchFind {
        generation: u64,
        matcher: SearchMatcher,
        line_start: u64,
        from: TextPosition,
        direction: SearchDirection,
        cancel: CancellationToken,
    },
    /// 匹配 `at` 是第几个：从检查点 `from` 数到它。
    SearchOrdinal {
        generation: u64,
        matcher: SearchMatcher,
        at: TextMatch,
        from: SearchCheckpoint,
        cancel: CancellationToken,
    },
    /// 第 `line` 行（从 0 数）的行首。
    LineStart { line: u64, seek: LineSeek },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowsRequest {
    Forward {
        from: RowStart,
        line_number: Option<u64>,
    },
    Backward {
        before: RowStart,
        line_number: Option<u64>,
    },
    Around {
        jump: TextJump,
        floor: Option<RowStart>,
        known: Option<LineCountAt>,
    },
}
