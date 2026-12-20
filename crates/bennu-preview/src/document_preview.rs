// 纯搬移：文档预览模型（分页状态机/渲染键/Poppler 元数据解析/LibreOffice
// 会话工作区）自 app-ui 下沉；宿主命令层仍在 app-ui（commands/document_preview），
// 经 app-ui 侧 re-export 消费本模块类型。
mod format;
mod grapheme_edges;
mod model;
mod pdfinfo;
mod resources;
pub(crate) mod text_layer;
mod workspace;

pub use format::{document_preview_format_for_path, DocumentPreviewFormat};
pub(crate) use format::OfficeDocumentFormat;
pub use model::{DocumentPageRenderOutcome, DocumentPageRenderResult, DocumentPageView, DocumentPrepareOutcome, DocumentPreviewMessage, DocumentViewportKey, PreparedDocumentPreview};
pub(crate) use model::{DocumentPageRenderRequest, DocumentPageTurn, DocumentPrepareRequest, DocumentPreviewRequestKey, DocumentScaleAxis, DocumentTextMessage, DocumentZoom, PageMarkKind, PagedDocumentPreview, PendingDocumentPreview, DOCUMENT_ZOOM_STEP};
// 原 app-ui 侧为 #[cfg(test)] 门控的测试用类型改为无条件 pub：app-ui 的
// cfg(test) 编译 bennu-preview 依赖时不会开启对方的 cfg(test)，门控会让
// app-ui 测试拿不到这些名字。
pub use model::{DocumentPageRequestKey, DocumentPageSize};
pub(crate) use model::DocumentPageRenderPlan;
pub(crate) use pdfinfo::{parse_pdfinfo_page_count, parse_pdfinfo_pages};
pub(crate) use resources::{MAX_DOCUMENT_PAGE_EDGE, MAX_DOCUMENT_PAGE_PIXELS};
pub(crate) use text_layer::{parse_bbox_layout, DocumentText, DocumentTextLayer, PageRect};
pub use workspace::DocumentPreviewWorkspace;
pub(crate) use workspace::OfficeDocumentPreviewWorkspace;
