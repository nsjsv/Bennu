use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use bennu_localization::tr;
use tokio_util::sync::CancellationToken;

use super::resources::{
    page_render_plan, render_width_bucket, select_render_set, ReadyDocumentPage,
    ReadyDocumentPageCache, RenderCandidate,
};
use super::text_layer::DocumentText;
use super::DocumentPreviewWorkspace;
use crate::picture::Picture;
use crate::preview::PreviewSize;
use crate::text_document::SearchDirection;

pub(crate) const MAX_DOCUMENT_PAGES: usize = 10_000;
/// 缩放相对默认的页宽（[`PageFit`]）：最小一半，最大四倍，按钮和按键一档 1.25 倍。
pub(crate) const DOCUMENT_MIN_ZOOM: f32 = 0.5;
pub(crate) const DOCUMENT_MAX_ZOOM: f32 = 4.0;
pub const DOCUMENT_ZOOM_STEP: f32 = 1.25;
const DOCUMENT_PAGE_SIDE_MARGIN: f32 = 12.0;
const DOCUMENT_PAGE_GAP: f32 = 12.0;

/// 没缩放时页多宽。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageFit {
    /// 铺满宽度：好读，往下滚。
    Width,
    /// 第一页整页看得全，像看一张图。
    WholePage,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentPreviewRequestKey {
    pub source_path: PathBuf,
    pub document_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentRenderKey {
    pub request: DocumentPreviewRequestKey,
    pub render_generation: u64,
    pub width_bucket: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentPageRequestKey {
    pub render: DocumentRenderKey,
    pub page_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentViewportKey {
    pub render: DocumentRenderKey,
    pub layout_generation: u64,
}

#[derive(Debug, Clone)]
pub struct DocumentPrepareRequest {
    pub key: DocumentPreviewRequestKey,
    /// Office 转换出来的 PDF 不能超过它（用户的文件本身在预览开始时已过了大小关）。
    pub max_file_bytes: u64,
    pub cancellation: CancellationToken,
}

#[derive(Debug, Clone)]
pub struct PendingDocumentPreview {
    pub key: DocumentPreviewRequestKey,
    pub cancellation: CancellationToken,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DocumentPageSize {
    pub width: f64,
    pub height: f64,
    pub(super) quarter_turn: bool,
}

impl DocumentPageSize {
    pub fn from_crop_box(mut width: f64, mut height: f64, rotation: i32) -> Result<Self, String> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err(tr!("PDF page has invalid dimensions"));
        }
        let quarter_turn = match rotation {
            0 | 180 => false,
            90 | 270 => true,
            _ => return Err(tr!("PDF page has invalid rotation")),
        };
        if quarter_turn {
            std::mem::swap(&mut width, &mut height);
        }
        let aspect_ratio = height / width;
        if !aspect_ratio.is_finite() || aspect_ratio <= 0.0 {
            return Err(tr!("PDF page has invalid dimensions"));
        }
        Ok(Self {
            width,
            height,
            quarter_turn,
        })
    }
}

#[derive(Debug, Clone)]
pub struct PreparedDocumentPreview {
    pub key: DocumentPreviewRequestKey,
    pub workspace: Arc<DocumentPreviewWorkspace>,
    pub pages: Vec<DocumentPageSize>,
}

#[derive(Debug, Clone)]
pub enum DocumentPrepareOutcome {
    Ready(PreparedDocumentPreview),
    Cancelled(DocumentPreviewRequestKey),
    Failed(DocumentPreviewRequestKey, String),
}

impl DocumentPrepareOutcome {
    pub(crate) fn key(&self) -> &DocumentPreviewRequestKey {
        match self {
            Self::Ready(prepared) => &prepared.key,
            Self::Cancelled(key) | Self::Failed(key, _) => key,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentScaleAxis {
    Width(u32),
    Height(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentPageRenderPlan {
    pub width: u32,
    pub height: u32,
    pub estimated_rgba_bytes: u64,
    pub scale_axis: DocumentScaleAxis,
}

#[derive(Debug, Clone)]
pub struct DocumentPageRenderRequest {
    pub key: DocumentPageRequestKey,
    pub workspace: Arc<DocumentPreviewWorkspace>,
    pub plan: DocumentPageRenderPlan,
    pub document_cancellation: CancellationToken,
    pub render_cancellation: CancellationToken,
}

#[derive(Debug, Clone)]
pub struct DocumentPageRenderResult {
    pub key: DocumentPageRequestKey,
    pub handle: Picture,
    pub width: u32,
    pub height: u32,
    pub rgba_bytes: u64,
}

#[derive(Debug, Clone)]
pub enum DocumentPageRenderOutcome {
    Ready(DocumentPageRenderResult),
    Cancelled(DocumentPageRequestKey),
    Failed(DocumentPageRequestKey, String),
}

impl DocumentPageRenderOutcome {
    pub(crate) fn key(&self) -> &DocumentPageRequestKey {
        match self {
            Self::Ready(result) => &result.key,
            Self::Cancelled(key) | Self::Failed(key, _) => key,
        }
    }
}

#[derive(Debug, Clone)]
pub enum DocumentPreviewMessage {
    Prepared(DocumentPrepareOutcome),
    PageRendered(DocumentPageRenderOutcome),
    Scrolled {
        key: DocumentViewportKey,
        offset_x: f32,
        offset_y: f32,
        viewport_height: f32,
        content_height: f32,
    },
    /// 按钮、+/-/0、Ctrl+滚轮。
    Zoomed(DocumentZoom),
    /// PageUp/PageDown/Home/End。
    PageTurned(DocumentPageTurn),
    /// 页码框里在打字（还没回车）。
    PageNumberEdited(String),
    /// 页码框里按了回车：跳到那一页。
    PageNumberSubmitted,
    /// 页码框没回车就不打了（按了 Esc、点了别处）：回到当前页的页码。
    PageNumberAbandoned,
    /// 文字层：搜索、拖选、复制。
    Text(DocumentTextMessage),
}

#[derive(Debug, Clone)]
pub enum DocumentTextMessage {
    Extracted {
        key: DocumentPreviewRequestKey,
        outcome: Result<Arc<DocumentText>, String>,
    },
    /// Ctrl+F。
    SearchOpened,
    QueryChanged(String),
    CaseToggled,
    /// F3 / Shift+F3、Enter / Shift+Enter、搜索条上的上下箭头。
    Stepped(SearchDirection),
    SearchClosed,
    /// 拖选中指针在第几页的哪（页内比例；只在拖着时报告）。
    PointerMoved {
        page: usize,
        x: f32,
        y: f32,
    },
    /// 按在第几页的哪：从这里开始选。
    Pressed {
        page: usize,
        x: f32,
        y: f32,
    },
    /// 双击在第几页的哪：选中那个词。
    DoubleClicked {
        page: usize,
        x: f32,
        y: f32,
    },
    Released,
    /// Ctrl+C。
    CopyRequested,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentZoom {
    In,
    Out,
    FitWidth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentPageTurn {
    Previous,
    Next,
    First,
    Last,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DocumentPageLayout {
    pub top: f32,
    pub height: f32,
}

pub enum DocumentPageView<'a> {
    Ready(&'a Picture),
    Error(&'a str),
    Loading,
    Deferred,
}

#[derive(Debug, Clone)]
pub struct PagedDocumentPreview {
    key: DocumentPreviewRequestKey,
    workspace: Arc<DocumentPreviewWorkspace>,
    pages: Vec<DocumentPageSize>,
    document_cancellation: CancellationToken,
    render_cancellation: CancellationToken,
    render_generation: u64,
    layout_generation: u64,
    width_bucket: u32,
    preview_size: PreviewSize,
    page_fit: PageFit,
    /// 相对默认页宽（`page_fit` 定的）的缩放；页宽 = 默认页宽 × zoom。
    zoom: f32,
    /// 屏幕缩放倍数：页按物理像素渲染，高分屏上字不糊。
    render_scale: f32,
    page_width: f32,
    viewport_offset: f32,
    /// 横向滚到哪（放大后页比视口宽）；翻页、跳页时保持。
    horizontal_offset: f32,
    viewport_height: f32,
    /// 页码框里还没回车的输入；None 时显示当前页。
    page_number_draft: Option<String>,
    text: text_state::TextState,
    display_heights: Vec<f32>,
    page_tops: Vec<f32>,
    content_height: f32,
    wanted_pages: Vec<usize>,
    current_render_set: Vec<usize>,
    queued: VecDeque<usize>,
    in_flight: BTreeSet<usize>,
    ready: ReadyDocumentPageCache,
    /// 缩放/改窗口换了渲染宽度后，上一档渲染好的页先拉伸着顶上，新的到了再换，不闪「正在渲染」。
    previous_renders: BTreeMap<usize, Picture>,
    failures: BTreeMap<usize, String>,
}

impl PagedDocumentPreview {
    pub(crate) fn new(
        prepared: PreparedDocumentPreview,
        document_cancellation: CancellationToken,
        preview_size: PreviewSize,
        page_fit: PageFit,
        render_scale: f32,
    ) -> Result<Self, String> {
        if prepared.pages.is_empty() || prepared.pages.len() > MAX_DOCUMENT_PAGES {
            return Err(tr!("PDF preview has an invalid page count"));
        }
        let render_scale = render_scale.max(1.0);
        let page_width = document_page_width(prepared.pages[0], preview_size, page_fit);
        let viewport_height = document_viewport_height(preview_size.height);
        let width_bucket = render_width_bucket(page_width * render_scale);
        let mut preview = Self {
            key: prepared.key,
            workspace: prepared.workspace,
            pages: prepared.pages,
            document_cancellation,
            render_cancellation: CancellationToken::new(),
            render_generation: 1,
            layout_generation: 1,
            width_bucket,
            preview_size,
            page_fit,
            zoom: 1.0,
            render_scale,
            page_width,
            viewport_offset: 0.0,
            horizontal_offset: 0.0,
            viewport_height,
            page_number_draft: None,
            text: text_state::TextState::default(),
            display_heights: Vec::new(),
            page_tops: Vec::new(),
            content_height: 0.0,
            wanted_pages: Vec::new(),
            current_render_set: Vec::new(),
            queued: VecDeque::new(),
            in_flight: BTreeSet::new(),
            ready: ReadyDocumentPageCache::default(),
            previous_renders: BTreeMap::new(),
            failures: BTreeMap::new(),
        };
        preview.rebuild_layout()?;
        preview.replace_render_window();
        Ok(preview)
    }

    pub fn render_key(&self) -> DocumentRenderKey {
        DocumentRenderKey {
            request: self.key.clone(),
            render_generation: self.render_generation,
            width_bucket: self.width_bucket,
        }
    }

    pub fn viewport_key(&self) -> DocumentViewportKey {
        DocumentViewportKey {
            render: self.render_key(),
            layout_generation: self.layout_generation,
        }
    }

    pub(crate) fn page_width(&self) -> f32 {
        self.page_width
    }

    pub fn content_height(&self) -> f32 {
        self.content_height
    }

    pub(crate) fn wanted_pages(&self) -> &[usize] {
        &self.wanted_pages
    }

    pub(crate) fn page_layout(&self, page_index: usize) -> Option<DocumentPageLayout> {
        Some(DocumentPageLayout {
            top: *self.page_tops.get(page_index)?,
            height: *self.display_heights.get(page_index)?,
        })
    }

    pub fn page_view(&self, page_index: usize) -> DocumentPageView<'_> {
        if let Some(page) = self.ready.get(page_index) {
            DocumentPageView::Ready(&page.handle)
        } else if let Some(handle) = self.previous_renders.get(&page_index) {
            DocumentPageView::Ready(handle)
        } else if let Some(error) = self.failures.get(&page_index) {
            DocumentPageView::Error(error)
        } else if self.current_render_set.contains(&page_index) {
            DocumentPageView::Loading
        } else {
            DocumentPageView::Deferred
        }
    }

    pub(crate) fn cancel(&self) {
        self.document_cancellation.cancel();
        self.render_cancellation.cancel();
    }

    pub(crate) fn update_viewport(
        &mut self,
        key: &DocumentViewportKey,
        horizontal_offset: f32,
        offset: f32,
        viewport_height: f32,
    ) -> bool {
        if key != &self.viewport_key() {
            return false;
        }
        self.horizontal_offset = horizontal_offset.max(0.0);
        let viewport_height = viewport_height.max(1.0);
        if (self.viewport_height - viewport_height).abs() > f32::EPSILON {
            self.layout_generation = self.layout_generation.wrapping_add(1);
        }
        self.viewport_height = viewport_height;
        self.viewport_offset =
            clamp_viewport_offset(offset, self.viewport_height, self.content_height);
        self.replace_render_window();
        true
    }

    pub(crate) fn resize(
        &mut self,
        preview_size: PreviewSize,
        page_fit: PageFit,
    ) -> Result<f32, String> {
        if self.preview_size == preview_size && self.page_fit == page_fit {
            return Ok(self.viewport_offset);
        }
        self.preview_size = preview_size;
        self.page_fit = page_fit;
        // 换了视口宽度，原来横向看到哪已经对不上。
        self.horizontal_offset = 0.0;
        self.relayout(self.zoom)
    }

    pub(crate) fn zoom(&self) -> f32 {
        self.zoom
    }

    /// 改缩放：看着的那页那一处不跑（按顶部页和页内比例还原）；返回新的纵向位置。
    pub(crate) fn set_zoom(&mut self, zoom: f32) -> Result<f32, String> {
        let zoom = zoom.clamp(DOCUMENT_MIN_ZOOM, DOCUMENT_MAX_ZOOM);
        if (zoom - self.zoom).abs() <= f32::EPSILON {
            return Ok(self.viewport_offset);
        }
        let offset = self.relayout(zoom)?;
        // 页面比视口宽了停在正中，两边一样多。
        self.horizontal_offset = self.centered_horizontal_offset();
        Ok(offset)
    }

    fn relayout(&mut self, zoom: f32) -> Result<f32, String> {
        let anchor = self.scroll_anchor();
        let next_page_width =
            document_page_width(self.pages[0], self.preview_size, self.page_fit) * zoom;
        let next_viewport_height = document_viewport_height(self.preview_size.height);
        let next_bucket = render_width_bucket(next_page_width * self.render_scale);
        self.zoom = zoom;
        self.layout_generation = self.layout_generation.wrapping_add(1);
        self.page_width = next_page_width;
        self.viewport_height = next_viewport_height;
        if next_bucket != self.width_bucket {
            self.render_cancellation.cancel();
            self.render_cancellation = CancellationToken::new();
            self.render_generation = self.render_generation.wrapping_add(1);
            self.width_bucket = next_bucket;
            self.in_flight.clear();
            let previous = std::mem::take(&mut self.ready);
            self.previous_renders = previous
                .pages
                .into_iter()
                .map(|(page_index, page)| (page_index, page.handle))
                .collect();
            self.failures.clear();
        }
        self.rebuild_layout()?;
        self.viewport_offset = self.offset_for_anchor(anchor);
        self.replace_render_window();
        Ok(self.viewport_offset)
    }

    pub(crate) fn drain_render_requests(
        &mut self,
        maximum_requests: usize,
    ) -> Vec<DocumentPageRenderRequest> {
        let available = maximum_requests.saturating_sub(self.in_flight.len());
        let render_key = self.render_key();
        let mut requests = Vec::with_capacity(available);
        for _ in 0..available {
            let Some(page_index) = self.queued.pop_front() else {
                break;
            };
            if !self.current_render_set.contains(&page_index)
                || self.ready.contains(page_index)
                || self.failures.contains_key(&page_index)
                || !self.in_flight.insert(page_index)
            {
                continue;
            }
            let Ok(plan) = page_render_plan(self.pages[page_index], self.width_bucket) else {
                self.in_flight.remove(&page_index);
                self.failures
                    .insert(page_index, tr!("PDF page exceeds the rendering budget"));
                continue;
            };
            requests.push(DocumentPageRenderRequest {
                key: DocumentPageRequestKey {
                    render: render_key.clone(),
                    page_index,
                },
                workspace: self.workspace.clone(),
                plan,
                document_cancellation: self.document_cancellation.clone(),
                render_cancellation: self.render_cancellation.clone(),
            });
        }
        requests
    }

    pub(crate) fn accept_page_outcome(&mut self, outcome: DocumentPageRenderOutcome) -> bool {
        let key = outcome.key().clone();
        if key.render != self.render_key() || key.page_index >= self.pages.len() {
            return false;
        }
        self.in_flight.remove(&key.page_index);
        match outcome {
            DocumentPageRenderOutcome::Ready(result) => {
                if !self.current_render_set.contains(&result.key.page_index) {
                    return true;
                }
                self.failures.remove(&result.key.page_index);
                self.previous_renders.remove(&result.key.page_index);
                self.ready.insert(
                    result.key.page_index,
                    ReadyDocumentPage {
                        handle: result.handle,
                        rgba_bytes: result.rgba_bytes,
                    },
                );
                self.reserve_ready_cache_for_current_set();
            }
            DocumentPageRenderOutcome::Failed(key, error) => {
                if self.current_render_set.contains(&key.page_index) {
                    self.failures.insert(key.page_index, error);
                }
            }
            DocumentPageRenderOutcome::Cancelled(_) => {}
        }
        true
    }

    fn rebuild_layout(&mut self) -> Result<(), String> {
        self.display_heights.clear();
        self.page_tops.clear();
        let mut top = 0.0_f32;
        for (index, page) in self.pages.iter().enumerate() {
            let height = (self.page_width as f64 * page.height / page.width) as f32;
            if !height.is_finite() || height <= 0.0 {
                return Err(tr!("PDF page %1 has invalid layout dimensions", index + 1));
            }
            self.page_tops.push(top);
            self.display_heights.push(height);
            top += height;
            if !top.is_finite() {
                return Err(tr!("PDF document layout height overflowed"));
            }
            if index + 1 < self.pages.len() {
                top += DOCUMENT_PAGE_GAP;
                if !top.is_finite() {
                    return Err(tr!("PDF document layout height overflowed"));
                }
            }
        }
        self.content_height = top.max(1.0);
        Ok(())
    }

    fn replace_render_window(&mut self) {
        self.wanted_pages = wanted_page_range(
            &self.page_tops,
            &self.display_heights,
            self.viewport_offset,
            self.viewport_height,
        );
        let viewport_center = self.viewport_offset + self.viewport_height / 2.0;
        let viewport_end = self.viewport_offset + self.viewport_height;
        let candidates = self
            .wanted_pages
            .iter()
            .filter_map(|page_index| {
                let layout = self.page_layout(*page_index)?;
                let plan = page_render_plan(self.pages[*page_index], self.width_bucket).ok()?;
                let page_center = layout.top + layout.height / 2.0;
                Some(RenderCandidate {
                    page_index: *page_index,
                    estimated_rgba_bytes: plan.estimated_rgba_bytes,
                    intersects_viewport: layout.top < viewport_end
                        && layout.top + layout.height > self.viewport_offset,
                    center_distance: (page_center - viewport_center).abs(),
                })
            })
            .collect::<Vec<_>>();
        self.current_render_set = select_render_set(candidates);
        self.failures
            .retain(|page_index, _| self.current_render_set.contains(page_index));
        self.previous_renders
            .retain(|page_index, _| self.current_render_set.contains(page_index));
        let ready_active = self
            .current_render_set
            .iter()
            .copied()
            .filter(|page_index| self.ready.contains(*page_index))
            .collect::<Vec<_>>();
        for page_index in ready_active {
            self.ready.touch(page_index);
        }
        self.reserve_ready_cache_for_current_set();
        self.queued = self
            .current_render_set
            .iter()
            .copied()
            .filter(|page_index| {
                !self.ready.contains(*page_index)
                    && !self.failures.contains_key(page_index)
                    && !self.in_flight.contains(page_index)
            })
            .collect();
    }

    fn reserve_ready_cache_for_current_set(&mut self) {
        let active = self
            .current_render_set
            .iter()
            .filter_map(|page_index| {
                page_render_plan(self.pages[*page_index], self.width_bucket)
                    .ok()
                    .map(|plan| (*page_index, plan.estimated_rgba_bytes))
            })
            .collect::<Vec<_>>();
        self.ready.reserve_for_active(&active);
    }

    fn scroll_anchor(&self) -> ScrollAnchor {
        let page_index =
            page_at_offset(&self.page_tops, &self.display_heights, self.viewport_offset);
        let page_top = self.page_tops[page_index];
        let page_height = self.display_heights[page_index];
        ScrollAnchor {
            page_index,
            page_fraction: ((self.viewport_offset - page_top) / page_height).clamp(0.0, 1.0),
        }
    }

    fn offset_for_anchor(&self, anchor: ScrollAnchor) -> f32 {
        let page_index = anchor.page_index.min(self.pages.len() - 1);
        let offset =
            self.page_tops[page_index] + self.display_heights[page_index] * anchor.page_fraction;
        clamp_viewport_offset(offset, self.viewport_height, self.content_height)
    }

    pub fn document_cancellation(&self) -> CancellationToken {
        self.document_cancellation.clone()
    }

    pub fn viewport_offset(&self) -> f32 {
        self.viewport_offset
    }

    pub fn current_render_pages(&self) -> &[usize] {
        &self.current_render_set
    }
}

#[derive(Debug, Clone, Copy)]
struct ScrollAnchor {
    page_index: usize,
    page_fraction: f32,
}

pub(crate) fn document_page_width(
    first_page: DocumentPageSize,
    room: PreviewSize,
    page_fit: PageFit,
) -> f32 {
    let full = (room.width - 2.0 * DOCUMENT_PAGE_SIDE_MARGIN).max(1.0);
    match page_fit {
        PageFit::Width => full,
        PageFit::WholePage => {
            let whole = f64::from(room.height) * first_page.width / first_page.height;
            // 往小取整：高出半个像素也会冒出滚动条。
            full.min(whole.floor().max(1.0) as f32)
        }
    }
}

pub(crate) fn document_viewport_height(preview_height: f32) -> f32 {
    preview_height.max(1.0)
}

fn wanted_page_range(
    page_tops: &[f32],
    page_heights: &[f32],
    viewport_offset: f32,
    viewport_height: f32,
) -> Vec<usize> {
    if page_tops.is_empty() {
        return Vec::new();
    }
    let viewport_end = viewport_offset + viewport_height.max(1.0);
    let first_visible = page_tops
        .partition_point(|top| *top <= viewport_offset)
        .saturating_sub(1)
        .min(page_tops.len() - 1);
    let first_visible = (first_visible..page_tops.len())
        .find(|index| page_tops[*index] + page_heights[*index] > viewport_offset)
        .unwrap_or(page_tops.len() - 1);
    let last_visible = (first_visible..page_tops.len())
        .take_while(|index| page_tops[*index] < viewport_end)
        .last()
        .unwrap_or(first_visible);
    let start = first_visible.saturating_sub(1);
    let end = (last_visible + 1).min(page_tops.len() - 1);
    (start..=end).collect()
}

fn page_at_offset(page_tops: &[f32], page_heights: &[f32], offset: f32) -> usize {
    let candidate = page_tops
        .partition_point(|top| *top <= offset)
        .saturating_sub(1)
        .min(page_tops.len() - 1);
    if offset > page_tops[candidate] + page_heights[candidate] && candidate + 1 < page_tops.len() {
        candidate + 1
    } else {
        candidate
    }
}

fn clamp_viewport_offset(offset: f32, viewport_height: f32, content_height: f32) -> f32 {
    offset
        .max(0.0)
        .min((content_height - viewport_height).max(0.0))
}

#[path = "model/paging.rs"]
mod paging;
#[path = "model/text_state.rs"]
mod text_state;
pub use text_state::PageMarkKind;

#[cfg(test)]
#[path = "model/tests.rs"]
mod tests;
