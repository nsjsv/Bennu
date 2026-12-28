//! 测试里把内存里的字节当文件打开，替引擎同步执行文档要的读取（行号统计与高亮除外），把结果
//! 交回文档，直到没有新请求。

use crate::text_document::rows::LineCountAt;
use std::ops::ControlFlow;

use super::*;

pub(crate) fn settle(document: &mut TextPreviewDocument, mut reads: Vec<TextRead>) {
    for _ in 0..50 {
        let mut next = Vec::new();
        for read in reads {
            next.extend(execute(document, read));
        }
        if next.is_empty() {
            return;
        }
        reads = next;
    }
    panic!("reads never settled");
}

pub(crate) fn execute(document: &mut TextPreviewDocument, read: TextRead) -> Vec<TextRead> {
    let source = document.source();
    let reader = RowReader {
        source: source.as_ref(),
        decoding: document.decoding(),
        len: document.len(),
    };
    match read {
        TextRead::Rows {
            generation,
            request,
        } => {
            let outcome = read_rows(
                source.as_ref(),
                document.decoding(),
                document.len(),
                request,
            )
            .map_err(|error| error.to_string());
            document.accept_rows(generation, request, outcome)
        }
        TextRead::Number {
            generation,
            line_start,
            known,
        } => {
            let outcome = reader
                .lines_before(line_start, known)
                .map_err(|error| error.to_string());
            document.accept_numbering(generation, line_start, outcome)
        }
        TextRead::SearchCount {
            generation,
            matcher,
            start,
            cancel,
        } => {
            let scanner = MatchScanner {
                reader,
                matcher: &matcher,
            };
            let mut progress = Vec::new();
            search_scan::count_from(&scanner, start, &cancel, &mut |step| {
                progress.push(step);
                ControlFlow::Continue(())
            });
            progress
                .into_iter()
                .flat_map(|step| document.accept_search_counted(generation, step))
                .collect()
        }
        TextRead::SearchFind {
            generation,
            matcher,
            line_start,
            from,
            direction,
            cancel,
        } => {
            let scanner = MatchScanner {
                reader,
                matcher: &matcher,
            };
            let outcome = find_match(&scanner, line_start, from, direction, &cancel)
                .map_err(|error| error.to_string());
            document.accept_search_found(generation, outcome)
        }
        TextRead::SearchOrdinal {
            generation,
            matcher,
            at,
            from,
            cancel,
        } => {
            let scanner = MatchScanner {
                reader,
                matcher: &matcher,
            };
            let outcome =
                match_ordinal(&scanner, at, from, &cancel).map_err(|error| error.to_string());
            document.accept_search_ordinal(generation, at, outcome);
            Vec::new()
        }
        TextRead::LineStart { line, seek } => {
            let outcome =
                line_start_for_number(&reader, line, seek).map_err(|error| error.to_string());
            document.accept_line_start(line, outcome)
        }
        TextRead::Count { .. } | TextRead::Highlight(_) | TextRead::HighlightRows(_) => Vec::new(),
    }
}

/// 把内存里的 UTF-8 字节当成文件打开，窗口读在 `jump` 处。
pub(crate) fn document_from_bytes(bytes: Vec<u8>, jump: TextJump) -> TextPreviewDocument {
    let opened = opened_from_bytes(bytes, jump, TextPreviewFormat::Plain);
    TextPreviewDocument::open(1, PathBuf::from("/tmp/text-preview-test.txt"), &opened).0
}

/// 内存里的 UTF-8 字节打开后的样子。Markdown、CSV 照真的那样解析出渲染形态。
pub(crate) fn opened_from_bytes(
    bytes: Vec<u8>,
    jump: TextJump,
    format: TextPreviewFormat,
) -> TextOpened {
    let whole = String::from_utf8_lossy(&bytes).into_owned();
    let markdown =
        (format == TextPreviewFormat::Markdown).then(|| Arc::new(Document::parse(&whole)));
    let table = (format == TextPreviewFormat::Delimited)
        .then(|| Arc::new(DelimitedTable::parse(&whole, true)));
    let len = bytes.len() as u64;
    let source: Arc<dyn ByteSource> = Arc::new(bytes);
    let decoding = TextDecoding::new(encoding_rs::UTF_8, 0);
    let reader = RowReader {
        source: source.as_ref(),
        decoding,
        len,
    };
    let known = Some(LineCountAt {
        offset: 0,
        lines_before: 0,
    });
    let batch = open::rows_around(&reader, jump, None, known).expect("rows");
    TextOpened {
        source,
        decoding,
        encoding_chosen: false,
        stamp: FileStamp {
            identity: (0, 0),
            len,
            modified: None,
            tail: Vec::new(),
        },
        batch,
        markdown,
        table,
        format,
    }
}
