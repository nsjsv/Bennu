//! 文本预览：把文档要的后台读取变成任务，把读回来的结果交回文档；查看器事件、文件
//! 变化、改编码重新打开也在这里。

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::task::Task;
use encoding_rs::Encoding;
use futures::{future, stream, StreamExt};
use tondo_ui::markdown::{Pictures, ReadingPlace};
use tondo_ui::Subscription;

use crate::article_links::LinkTarget;
use crate::article_pictures::{article_pictures, PictureLoaded};
use crate::preview::{PreviewContent, PreviewState};
use crate::preview_message::{ArticleLinkMessage, PreviewMessage};
use crate::text_document::{
    check_file_change, count_lines, count_matches, find_match, highlight_worker,
    line_start_for_number, match_ordinal, read_rows, text_file_watch_subscription, ClipboardTarget,
    FileChange, MatchScanner, RowReader, TextJump, TextOpened, TextPreviewDocument, TextRead,
    TextReadReply, TextReadReplyKind, TextViewerEvent,
};
use crate::text_editing::{read_editable, EditableText};
use crate::text_preview_loading::{reopen_text_preview, TextEncodingChoice};

impl super::PreviewEngine {
    /// 新打开的文本：建文档，开始后台统计行号。
    pub(crate) fn open_text_document(
        &mut self,
        path: PathBuf,
        opened: &Arc<TextOpened>,
    ) -> Task<PreviewMessage> {
        self.text_preview_generation = self.text_preview_generation.wrapping_add(1);
        let (mut document, reads) =
            TextPreviewDocument::open(self.text_preview_generation, path, opened);
        let earlier = self.text_preview_document.take();
        let earlier = earlier.filter(|earlier| earlier.path() == document.path());
        let earlier = earlier.map_or_else(Pictures::default, |earlier| earlier.pictures().clone());
        // 网盘上的先拷到本机再看，图还在原来那边。
        let shown = self.preview_shown_path.as_deref();
        let article = shown.unwrap_or(document.path()).to_path_buf();
        let pictures = show_pictures(&mut document, &article, &earlier);
        let task = Task::batch([text_read_tasks(&document, reads), pictures]);
        self.text_preview_document = Some(document);
        task
    }

    pub(crate) fn handle_text_viewer_event(
        &mut self,
        event: TextViewerEvent,
    ) -> Task<PreviewMessage> {
        let Some(document) = self.active_text_preview_document_mut() else {
            return Task::none();
        };
        match event {
            TextViewerEvent::ViewportChanged(viewport) => {
                let reads = document.accept_viewport(viewport);
                text_read_tasks(document, reads)
            }
            TextViewerEvent::JumpRequested(jump) => {
                let reads = document.jump_to(jump);
                text_read_tasks(document, reads)
            }
            // 视图设置归宿主，引擎的 handle 已经把它还给宿主。
            TextViewerEvent::ChangeView(_) => Task::none(),
            TextViewerEvent::Find(event) => self.handle_find_event(event),
            TextViewerEvent::CopyRefused => {
                document.refuse_copy();
                Task::none()
            }
            TextViewerEvent::CopyRefusalSeen => {
                document.hide_copy_refusal();
                Task::none()
            }
            TextViewerEvent::CopyRequested { from, to, target } => {
                let source = document.source();
                let decoding = document.decoding();
                let len = document.len();
                read_task(document.id(), move || {
                    let reader = RowReader {
                        source: source.as_ref(),
                        decoding,
                        len,
                    };
                    TextReadReplyKind::Selection {
                        target,
                        outcome: reader
                            .text_between(from, to)
                            .map_err(|error| error.to_string()),
                    }
                })
            }
        }
    }

    /// 点了文章里的链接：在后台找它通到哪，找到了还给宿主打开，打不开说一声。
    pub(crate) fn follow_article_link(
        &mut self,
        message: ArticleLinkMessage,
    ) -> Result<Task<PreviewMessage>, Box<PreviewMessage>> {
        if let ArticleLinkMessage::Open(_) = message {
            return Err(Box::new(PreviewMessage::ArticleLink(message)));
        }
        let shown = self.preview_shown_path.clone();
        // 文章关了：没有地方说了。
        let Some(document) = self.active_text_preview_document_mut() else {
            return Ok(Task::none());
        };
        match message {
            ArticleLinkMessage::Clicked(link) => {
                let article = shown.unwrap_or_else(|| document.path().to_path_buf());
                return Ok(Task::perform(LinkTarget::find(article, link), |found| {
                    PreviewMessage::ArticleLink(match found {
                        Ok(target) => ArticleLinkMessage::Open(target),
                        Err(reason) => ArticleLinkMessage::Opened(Err(reason)),
                    })
                }));
            }
            ArticleLinkMessage::Open(_) | ArticleLinkMessage::Opened(Ok(())) => {}
            ArticleLinkMessage::Opened(Err(reason)) => document.link_failure.tell(reason),
            ArticleLinkMessage::FailureSeen => document.link_failure.hide(),
        }
        Ok(Task::none())
    }

    pub(crate) fn accept_text_read(
        &mut self,
        document_id: u64,
        reply: TextReadReply,
    ) -> Task<PreviewMessage> {
        let Some(document) = self
            .active_text_preview_document_mut()
            .filter(|document| document.id() == document_id)
        else {
            return Task::none();
        };
        match reply.0 {
            TextReadReplyKind::Rows {
                generation,
                request,
                outcome,
            } => {
                let reads = document.accept_rows(generation, request, outcome);
                text_read_tasks(document, reads)
            }
            TextReadReplyKind::Number {
                generation,
                line_start,
                outcome,
            } => {
                let reads = document.accept_numbering(generation, line_start, outcome);
                text_read_tasks(document, reads)
            }
            TextReadReplyKind::Index(progress) => {
                let reads = document.accept_index_progress(progress);
                text_read_tasks(document, reads)
            }
            TextReadReplyKind::HighlightLanguage(language) => {
                let reads = document.accept_highlight_language(language);
                text_read_tasks(document, reads)
            }
            TextReadReplyKind::HighlightRows(rows) => {
                let reads = document.accept_highlight_rows(rows);
                text_read_tasks(document, reads)
            }
            TextReadReplyKind::SearchCounted {
                generation,
                progress,
            } => {
                let reads = document.accept_search_counted(generation, progress);
                text_read_tasks(document, reads)
            }
            TextReadReplyKind::SearchFound {
                generation,
                outcome,
            } => {
                let reads = document.accept_search_found(generation, outcome);
                text_read_tasks(document, reads)
            }
            TextReadReplyKind::SearchOrdinal {
                generation,
                at,
                outcome,
            } => {
                document.accept_search_ordinal(generation, at, outcome);
                Task::none()
            }
            TextReadReplyKind::LineStart { line, outcome } => self.accept_line_start(line, outcome),
            TextReadReplyKind::FileChecked(outcome) => self.accept_text_file_check(outcome),
            TextReadReplyKind::Selection {
                target,
                outcome: Ok(text),
            } if !text.is_empty() => crate::task::write_clipboard(target, text),
            TextReadReplyKind::Selection { .. } => Task::none(),
            TextReadReplyKind::Reopened(outcome) => self.accept_reopened_text(outcome),
            TextReadReplyKind::Picture(PictureLoaded { wanted, answer }) => {
                document.pictures().put(&wanted, answer);
                Task::none()
            }
        }
    }

    /// 文件监视说可能变了：后台比对文件戳。
    pub(crate) fn handle_text_file_changed(&mut self, document_id: u64) -> Task<PreviewMessage> {
        let Some(document) = self
            .active_text_preview_document_mut()
            .filter(|document| document.id() == document_id)
        else {
            return Task::none();
        };
        let path = document.path().to_path_buf();
        let stamp = document.stamp().clone();
        read_task(document.id(), move || {
            TextReadReplyKind::FileChecked(
                check_file_change(&path, &stamp).map_err(|error| error.to_string()),
            )
        })
    }

    /// 用户指定编码：按新编码重新打开，停在原来的位置。
    pub(crate) fn select_text_preview_encoding(
        &mut self,
        encoding: &'static Encoding,
    ) -> Task<PreviewMessage> {
        self.reopen_text_document(TextEncodingChoice::Chosen(encoding))
    }

    /// 当前文本预览的文件监视；没有文本预览时没有订阅。
    pub fn text_file_watch_subscription(&self) -> Subscription<PreviewMessage> {
        match self.active_text_preview_document() {
            Some(document) => text_file_watch_subscription(document.id(), document.path()),
            None => Subscription::none(),
        }
    }

    fn accept_text_file_check(
        &mut self,
        outcome: Result<(FileChange, Option<crate::text_document::FileStamp>), String>,
    ) -> Task<PreviewMessage> {
        let Ok((change, stamp)) = outcome else {
            return Task::none();
        };
        let Some(document) = self.active_text_preview_document_mut() else {
            return Task::none();
        };
        match (change, stamp) {
            (FileChange::Appended { .. }, Some(stamp)) => {
                let reads = document.accept_append(stamp);
                text_read_tasks(document, reads)
            }
            (FileChange::Rewritten, _) => {
                let choice = if document.encoding_chosen() {
                    TextEncodingChoice::Chosen(document.encoding())
                } else {
                    TextEncodingChoice::Detect
                };
                self.reopen_text_document(choice)
            }
            // 被删：已打开的句柄还能读，继续显示（第六轮决定）。
            _ => Task::none(),
        }
    }

    /// 同一路径重新打开（文件改写、改编码），落点是原视口顶部那一行，原来贴着末尾的到末尾。
    fn reopen_text_document(&mut self, choice: TextEncodingChoice) -> Task<PreviewMessage> {
        let Some(document) = self.active_text_preview_document_mut() else {
            return Task::none();
        };
        let jump = match document.viewport() {
            Some(viewport) if viewport.at_bottom => TextJump::End,
            Some(viewport) => TextJump::Offset(viewport.first_row),
            None => TextJump::Start,
        };
        let path = document.path().to_path_buf();
        let format = document.format();
        let document_id = document.id();
        Task::perform(
            reopen_text_preview(path, choice, format, jump),
            move |outcome| PreviewMessage::TextRead {
                document: document_id,
                reply: TextReadReply(TextReadReplyKind::Reopened(outcome.map(Arc::new))),
            },
        )
    }

    fn accept_reopened_text(
        &mut self,
        outcome: Result<Arc<TextOpened>, String>,
    ) -> Task<PreviewMessage> {
        let Some(previous) = self.active_text_preview_document_mut() else {
            return Task::none();
        };
        let path = previous.path().to_path_buf();
        let mode = previous.rendered_preview_mode();
        let find = previous.carried_find();
        let places = previous.reading_places().clone();
        match outcome {
            Ok(opened) => {
                let mut task = self.open_text_document(path.clone(), &opened);
                if let Some(document) = self.text_preview_document.as_mut() {
                    document.keep_reading_at(places);
                    let mut reads = document.select_rendered_preview_mode(mode);
                    reads.extend(document.restore_find(find));
                    task = Task::batch([task, text_read_tasks(document, reads)]);
                }
                self.preview = Some(PreviewState::Ready(PreviewContent::Text { path, opened }));
                task
            }
            Err(error) => {
                self.text_preview_document = None;
                self.preview = Some(PreviewState::Error(error));
                Task::none()
            }
        }
    }

    pub(crate) fn active_text_preview_document_mut(&mut self) -> Option<&mut TextPreviewDocument> {
        let path = active_text_preview_path(self.preview.as_ref())?.to_path_buf();
        self.text_preview_document
            .as_mut()
            .filter(|document| document.path() == path)
    }

    pub(crate) fn active_text_preview_document(&self) -> Option<&TextPreviewDocument> {
        let path = active_text_preview_path(self.preview.as_ref())?;
        self.text_preview_document
            .as_ref()
            .filter(|document| document.path() == path)
    }

    /// 正在看的是能就地改的 Markdown。先拷到本机再看的（网盘上的、以管理员身份看的、压缩包里的）不能：改的是那份拷贝。
    pub fn markdown_to_edit(&self) -> Option<MarkdownToEdit<'_>> {
        let document = self.active_text_preview_document()?;
        let is_the_file_itself = self.preview_shown_path.as_deref() == Some(document.path());
        (document.has_rendered_markdown() && is_the_file_itself)
            .then_some(MarkdownToEdit { document })
    }
}

/// 见 [`super::PreviewEngine::markdown_to_edit`]。
pub struct MarkdownToEdit<'a> {
    document: &'a TextPreviewDocument,
}

impl MarkdownToEdit<'_> {
    pub fn path(&self) -> &Path {
        self.document.path()
    }

    /// 预览窗口里看到了哪：编辑器从这里接着。
    pub fn place(&self) -> &ReadingPlace {
        self.document
            .reading_places()
            .on(super::PreviewLoadSurface::StandaloneWindow)
    }

    /// 预览里的图：编辑器接着显示。
    pub fn pictures(&self) -> &Pictures {
        self.document.pictures()
    }

    /// 整篇读出来，按现在显示用的编码解。
    pub fn read(&self) -> impl Future<Output = Result<EditableText, String>> + Send + 'static {
        read_editable(self.document.path().to_path_buf(), self.document.decoding())
    }
}

/// 是文章就给它供图，在 `article` 旁边找；`earlier` 是同一个文件上回打开时的，接着显示。
fn show_pictures(
    document: &mut TextPreviewDocument,
    article: &Path,
    earlier: &Pictures,
) -> Task<PreviewMessage> {
    if !document.has_rendered_markdown() {
        return Task::none();
    }
    let (fetch, loaded) = article_pictures(article);
    document.keep_pictures(earlier.carried_on(fetch));
    let document_id = document.id();
    Task::run(loaded, move |loaded| PreviewMessage::TextRead {
        document: document_id,
        reply: TextReadReply(TextReadReplyKind::Picture(loaded)),
    })
}

/// 文档要的读取变成后台任务。
pub(super) fn text_read_tasks(
    document: &TextPreviewDocument,
    reads: Vec<TextRead>,
) -> Task<PreviewMessage> {
    let document_id = document.id();
    let source = document.source();
    let decoding = document.decoding();
    let len = document.len();
    let path = document.path().to_path_buf();
    Task::batch(reads.into_iter().map(|read| match read {
        TextRead::Rows {
            generation,
            request,
        } => {
            let source = Arc::clone(&source);
            read_task(document_id, move || TextReadReplyKind::Rows {
                generation,
                request,
                outcome: read_rows(source.as_ref(), decoding, len, request)
                    .map_err(|error| error.to_string()),
            })
        }
        TextRead::Number {
            generation,
            line_start,
            known,
        } => {
            let source = Arc::clone(&source);
            read_task(document_id, move || {
                let reader = RowReader {
                    source: source.as_ref(),
                    decoding,
                    len,
                };
                TextReadReplyKind::Number {
                    generation,
                    line_start,
                    outcome: reader
                        .lines_before(line_start, known)
                        .map_err(|error| error.to_string()),
                }
            })
        }
        TextRead::Count {
            start,
            first_checkpoint,
            len,
            cancel,
        } => Task::run(
            count_lines(
                Arc::clone(&source),
                decoding,
                len,
                start,
                first_checkpoint,
                cancel,
            ),
            move |progress| PreviewMessage::TextRead {
                document: document_id,
                reply: TextReadReply(TextReadReplyKind::Index(progress)),
            },
        ),
        TextRead::Highlight(start) => Task::perform(
            highlight_worker(Arc::clone(&source), decoding, path.clone(), len, start),
            move |language| PreviewMessage::TextRead {
                document: document_id,
                reply: TextReadReply(TextReadReplyKind::HighlightLanguage(language)),
            },
        ),
        TextRead::SearchCount {
            generation,
            matcher,
            start,
            cancel,
        } => Task::run(
            count_matches(Arc::clone(&source), decoding, len, matcher, start, cancel),
            move |progress| PreviewMessage::TextRead {
                document: document_id,
                reply: TextReadReply(TextReadReplyKind::SearchCounted {
                    generation,
                    progress,
                }),
            },
        ),
        TextRead::SearchFind {
            generation,
            matcher,
            line_start,
            from,
            direction,
            cancel,
        } => {
            let source = Arc::clone(&source);
            read_task(document_id, move || {
                let scanner = MatchScanner {
                    reader: RowReader {
                        source: source.as_ref(),
                        decoding,
                        len,
                    },
                    matcher: &matcher,
                };
                TextReadReplyKind::SearchFound {
                    generation,
                    outcome: find_match(&scanner, line_start, from, direction, &cancel)
                        .map_err(|error| error.to_string()),
                }
            })
        }
        TextRead::SearchOrdinal {
            generation,
            matcher,
            at,
            from,
            cancel,
        } => {
            let source = Arc::clone(&source);
            read_task(document_id, move || {
                let scanner = MatchScanner {
                    reader: RowReader {
                        source: source.as_ref(),
                        decoding,
                        len,
                    },
                    matcher: &matcher,
                };
                TextReadReplyKind::SearchOrdinal {
                    generation,
                    at,
                    outcome: match_ordinal(&scanner, at, from, &cancel)
                        .map_err(|error| error.to_string()),
                }
            })
        }
        TextRead::LineStart { line, seek } => {
            let source = Arc::clone(&source);
            read_task(document_id, move || {
                let reader = RowReader {
                    source: source.as_ref(),
                    decoding,
                    len,
                };
                TextReadReplyKind::LineStart {
                    line,
                    outcome: line_start_for_number(&reader, line, seek)
                        .map_err(|error| error.to_string()),
                }
            })
        }
        // 被更新的请求替换（回复取消）时没有消息。
        TextRead::HighlightRows(reply) => Task::run(
            stream::once(reply).filter_map(|rows| future::ready(rows.ok())),
            move |rows| PreviewMessage::TextRead {
                document: document_id,
                reply: TextReadReply(TextReadReplyKind::HighlightRows(rows)),
            },
        ),
    }))
}

/// 阻塞读取放进线程池，结果包成消息。
fn read_task(
    document_id: u64,
    work: impl FnOnce() -> TextReadReplyKind + Send + 'static,
) -> Task<PreviewMessage> {
    Task::perform(
        async move {
            match tokio::task::spawn_blocking(work).await {
                Ok(reply) => reply,
                // 读取代码里的 panic 是缺陷，照样抛出；只有运行时关闭时才会被取消。
                Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
                Err(error) => TextReadReplyKind::Selection {
                    target: ClipboardTarget::Standard,
                    outcome: Err(error.to_string()),
                },
            }
        },
        move |reply| PreviewMessage::TextRead {
            document: document_id,
            reply: TextReadReply(reply),
        },
    )
}

fn active_text_preview_path(preview: Option<&PreviewState>) -> Option<&Path> {
    match preview? {
        PreviewState::Ready(PreviewContent::Text { path, .. }) => Some(path.as_path()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
