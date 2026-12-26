//! 文档预览状态机：自 app-ui 的 preview_state/document.rs 迁入
//! （impl FileBrowser → impl PreviewEngine，逐字节保真；命令直连本
//! crate 命令层）。宿主依赖以参数注入：排版视口（面板/窗口几何归宿主）、
//! 滚动部件 id（smooth_scroll 管道归宿主）、大小上限（宿主实时读配置）、
//! 会话保存与滚动条临时显示（宿主域，见转发层）。

use std::path::PathBuf;

use crate::task::Task;
use tokio_util::sync::CancellationToken;

use crate::commands::document_preview::{prepare_document_command, render_document_page_command};
use crate::commands::preview::measure_preview_display_command;
use crate::document_preview::{
    DocumentPageRenderOutcome, DocumentPageTurn, DocumentPrepareOutcome, DocumentPrepareRequest,
    DocumentPreviewRequestKey, DocumentViewportKey, DocumentZoom, PageFit, PagedDocumentPreview,
    PendingDocumentPreview, DOCUMENT_ZOOM_STEP,
};
use crate::preview::{PreviewContent, PreviewSize, PreviewState, PreviewWindowProfile};
use crate::preview_message::PreviewMessage;
use crate::text_preview_viewer::focus_preview_keyboard;

const DOCUMENT_RENDER_REQUESTS_PER_PREVIEW: usize = 2;
const DOCUMENT_CONTENT_HEIGHT_TOLERANCE: f32 = 1.0;

impl super::PreviewEngine {
    pub fn start_document_preview(
        &mut self,
        path: PathBuf,
        max_file_bytes: u64,
    ) -> Task<PreviewMessage> {
        let window_command =
            self.preview_window_presentation_command(PreviewWindowProfile::Regular);
        self.clear_preview();
        self.document_preview_generation = self.document_preview_generation.wrapping_add(1);
        let key = DocumentPreviewRequestKey {
            source_path: path.clone(),
            document_generation: self.document_preview_generation,
        };
        let cancellation = CancellationToken::new();
        self.pending_document_preview = Some(PendingDocumentPreview {
            key: key.clone(),
            cancellation: cancellation.clone(),
        });
        self.preview = Some(PreviewState::Loading(path));

        // 屏幕在准备文档的工夫里就量好了：页按物理像素渲染，高分屏上字不糊。
        Task::batch([
            window_command,
            measure_preview_display_command(),
            prepare_document_command(DocumentPrepareRequest {
                key,
                max_file_bytes,
                cancellation,
            }),
        ])
    }

    pub fn accept_document_preview_prepared(
        &mut self,
        outcome: DocumentPrepareOutcome,
        layout_size: PreviewSize,
        page_fit: PageFit,
    ) -> Task<PreviewMessage> {
        let key = outcome.key().clone();
        let is_current = self
            .pending_document_preview
            .as_ref()
            .is_some_and(|pending| pending.key == key)
            && matches!(
                &self.preview,
                Some(PreviewState::Loading(path)) if path == &key.source_path
            );
        if !is_current {
            return Task::none();
        }
        let Some(pending) = self.pending_document_preview.take() else {
            return Task::none();
        };

        match outcome {
            DocumentPrepareOutcome::Ready(prepared) => {
                // 页面按呈现面视口排版:独立窗口用窗口尺寸,面板用面板宽度。
                let document = match PagedDocumentPreview::new(
                    prepared,
                    pending.cancellation,
                    layout_size,
                    page_fit,
                    self.display_scale(),
                ) {
                    Ok(document) => document,
                    Err(error) => {
                        self.preview = Some(PreviewState::Error(error));
                        return Task::none();
                    }
                };
                self.text_preview_document = None;
                self.clear_audio_preview();
                self.clear_video_preview();
                self.preview = Some(PreviewState::Ready(PreviewContent::PagedDocument(
                    Box::new(document),
                )));
                // 独立窗口一打开键盘就归文档（缩放、翻页键）；面板点一下才归它。
                let focus =
                    if self.preview_load_surface == super::PreviewLoadSurface::StandaloneWindow {
                        focus_preview_keyboard()
                    } else {
                        Task::none()
                    };
                Task::batch([self.schedule_document_page_renders(), focus])
            }
            DocumentPrepareOutcome::Failed(_, error) => {
                self.text_preview_document = None;
                self.clear_audio_preview();
                self.clear_video_preview();
                self.preview = Some(PreviewState::Error(error));
                Task::none()
            }
            DocumentPrepareOutcome::Cancelled(_) => Task::none(),
        }
    }

    pub fn accept_document_page_rendered(
        &mut self,
        outcome: DocumentPageRenderOutcome,
    ) -> Task<PreviewMessage> {
        let Some(document) = self.active_document_preview_mut() else {
            return Task::none();
        };
        if !document.accept_page_outcome(outcome) {
            return Task::none();
        }
        self.schedule_document_page_renders()
    }

    /// 视口滚动回流：Some 表示视口确有变化，宿主需按原语义临时显示
    /// 滚动条并执行返回的渲染调度；None 表示过期/无效事件，原样空操作。
    pub fn handle_document_preview_scrolled(
        &mut self,
        key: DocumentViewportKey,
        offset_x: f32,
        offset_y: f32,
        viewport_height: f32,
        content_height: f32,
    ) -> Option<Task<PreviewMessage>> {
        if !offset_y.is_finite()
            || !offset_x.is_finite()
            || !viewport_height.is_finite()
            || !content_height.is_finite()
            || viewport_height <= 0.0
            || content_height <= 0.0
        {
            return None;
        }
        let document = self.active_document_preview_mut()?;
        if (document.content_height() - content_height).abs() > DOCUMENT_CONTENT_HEIGHT_TOLERANCE
            || !document.update_viewport(&key, offset_x, offset_y, viewport_height)
        {
            return None;
        }
        Some(self.schedule_document_page_renders())
    }

    /// 文档照给它的地方重排；给的地方没变时什么都不做。
    pub(super) fn fit_document_preview(
        &mut self,
        size: PreviewSize,
        page_fit: PageFit,
    ) -> Task<PreviewMessage> {
        let Some(document) = self.active_document_preview_mut() else {
            return Task::none();
        };
        let before = document.viewport_key();
        if let Err(error) = document.resize(size, page_fit) {
            document.cancel();
            self.preview = Some(PreviewState::Error(error));
            return Task::none();
        }
        if document.viewport_key() == before {
            return Task::none();
        }
        self.schedule_document_page_renders()
    }

    /// 缩放：看着的地方不跑，放大后横向滚到正中。
    pub fn zoom_document_preview(&mut self, zoom: DocumentZoom) -> Task<PreviewMessage> {
        let Some(document) = self.active_document_preview_mut() else {
            return Task::none();
        };
        let target = match zoom {
            DocumentZoom::In => document.zoom() * DOCUMENT_ZOOM_STEP,
            DocumentZoom::Out => document.zoom() / DOCUMENT_ZOOM_STEP,
            DocumentZoom::FitWidth => 1.0,
        };
        if let Err(error) = document.set_zoom(target) {
            document.cancel();
            self.preview = Some(PreviewState::Error(error));
            return Task::none();
        }
        self.schedule_document_page_renders()
    }

    /// PageUp/PageDown/Home/End：滚到目标页页头，横向位置不动。
    pub fn turn_document_page(&mut self, turn: DocumentPageTurn) -> Task<PreviewMessage> {
        let Some(document) = self.active_document_preview_mut() else {
            return Task::none();
        };
        let page = document.page_after_turn(turn);
        self.scroll_document_to_page(page)
    }

    pub fn edit_document_page_number(&mut self, draft: String) -> Task<PreviewMessage> {
        if let Some(document) = self.active_document_preview_mut() {
            document.edit_page_number(draft);
        }
        Task::none()
    }

    pub fn abandon_document_page_number(&mut self) -> Task<PreviewMessage> {
        if let Some(document) = self.active_document_preview_mut() {
            document.abandon_page_number();
        }
        Task::none()
    }

    /// 页码框回车：跳过去，框里回到显示当前页。
    pub fn submit_document_page_number(&mut self) -> Task<PreviewMessage> {
        let Some(page) = self
            .active_document_preview_mut()
            .and_then(PagedDocumentPreview::take_page_number)
        else {
            return Task::none();
        };
        self.scroll_document_to_page(page)
    }

    fn scroll_document_to_page(&mut self, page: usize) -> Task<PreviewMessage> {
        let Some(document) = self.active_document_preview_mut() else {
            return Task::none();
        };
        document.scroll_to_page(page);
        self.schedule_document_page_renders()
    }

    pub(crate) fn cancel_document_preview(&mut self) {
        if let Some(pending) = self.pending_document_preview.take() {
            pending.cancellation.cancel();
        }
        if let Some(PreviewState::Ready(PreviewContent::PagedDocument(document))) = &self.preview {
            document.cancel();
        }
    }

    pub(super) fn schedule_document_page_renders(&mut self) -> Task<PreviewMessage> {
        let Some(document) = self.active_document_preview_mut() else {
            return Task::none();
        };
        let requests = document.drain_render_requests(DOCUMENT_RENDER_REQUESTS_PER_PREVIEW);
        Task::batch(requests.into_iter().map(render_document_page_command))
    }

    pub fn active_document_preview_mut(&mut self) -> Option<&mut PagedDocumentPreview> {
        match &mut self.preview {
            Some(PreviewState::Ready(PreviewContent::PagedDocument(document))) => {
                Some(document.as_mut())
            }
            _ => None,
        }
    }
}
