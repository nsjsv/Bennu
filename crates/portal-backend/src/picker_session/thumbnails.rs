//! 会话级缩略图调度：可见区间裁剪、并发限流、失败 backoff、LRU 就绪表。
//! 参考主软件 `app-ui/src/thumbnail_cache.rs` 的队列思路做会话架构精简版：
//! 请求在会话内积攒（`queued`），main 层在每条会话消息处理后 drain 并
//! `Task::perform` 发起加载，结果经 `SessionMessage::ThumbnailReady`
//! 回信——滚动类消息绕过 `SessionEffect` 路径，drain 机制对滚动路径与
//! update 路径统一生效。本模块不 import iced 类型，可脱离窗口单测。

use bennu_theme::scroll_report::ScrollMotion;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bennu_theme::column_geometry::ColumnEntryGeometry;
use file_core::DirectoryEntry;
// 本模块名与 crate 同名，mod.rs 侧的 `use thumbnails::…` 解析到本模块；
// 这两类需要出现在 SessionMessage 定义里，经本模块再导出（与 scrollbar
// 模块再导出 ScrollbarViewport 同一模式）。
use thumbnails::ThumbnailKey;
pub(crate) use thumbnails::{CachedThumbnail, ThumbnailRequest};

use super::columns::COLUMNS_SCALE;
use super::scrollbar::SessionScrollRegion;
use super::view_mode::LIST_THUMBNAIL_EDGE;
use super::{PickerRow, PickerSession, PickerViewMode};

#[cfg(test)]
use super::expansion::LIST_ROW_STRIDE;
#[cfg(test)]
use super::scrollbar::ScrollbarViewport;

/// 行内缩略图生成档位已由 view_mode 子模块按视图模式给出（列表 128 /
/// 大图 thumbnail_edge(96)）；本常量仅剩测试夹具使用。
#[cfg(test)]
const THUMBNAIL_MAX_EDGE: u32 = 96;
/// 同时在途的生成请求数：portal 是轻量弹窗，固定 4 而不跟随核数。
const MAX_IN_FLIGHT: usize = 4;
/// 就绪表 LRU 上限：CachedThumbnail 只持路径不驻留像素，2048 项成本
/// 可忽略；跨目录保留（返回原目录即时显示）。
const READY_LIMIT: usize = 2048;
/// 失败 backoff：损坏图回落图标后 60s 内不重试，防止重试风暴。
const FAILURE_BACKOFF: Duration = Duration::from_secs(60);
/// 可见区间前后各多取的行数：滚动惯性期间提前请求即将进入的行。
/// 数值由 view_mode 子模块的可见窗口换算消费，保留常量单源在本模块。
pub(super) const VISIBLE_MARGIN_ROWS: isize = 8;

/// 回信失败标记。`ThumbnailError` 不实现 Clone，而 SessionMessage 必须
/// 整体 Clone（iced widget 的 Element 转换要求 Message: Clone）；错误
/// 细节由 main 层在边界用 tracing 记录一次，会话层只需要"失败"事实
/// 来记 backoff。
#[derive(Debug, Clone)]
pub(crate) struct ThumbnailLoadFailed;

/// 出队的一个请求：行里的读缓存或生成；预览档位只读缓存——第一次预览时那一档由解原图顺带存
/// （`PreviewThumbnailStore`），再单独生成等于同一张大图解两遍。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DueThumbnail {
    Row(ThumbnailRequest),
    Preview(ThumbnailRequest),
}

impl DueThumbnail {
    pub(crate) fn request(&self) -> &ThumbnailRequest {
        match self {
            Self::Row(request) | Self::Preview(request) => request,
        }
    }
}

/// 缩略图调度状态：就绪表（LRU）、在途集合、排队队列、失败 backoff。
#[derive(Debug)]
pub(crate) struct SessionThumbnailState {
    /// 与主程序同一个位置（`thumbnails::thumbnail_cache_dir`）。
    cache_dir: PathBuf,
    /// 按源路径存最新就绪图，附带其请求档位：列表 128 档就绪后切到大图
    /// 必须能判出“档位不足”并补请求 192 档，否则大图永远显示小图。
    /// 不用像素尺寸判定：小原图的缩略图永远达不到档位，会反复重请求。
    ready: HashMap<PathBuf, (u32, CachedThumbnail)>,
    /// ready 的插入顺序（LRU 淘汰依据；同源重复就绪先移除旧序防重复）。
    ready_order: VecDeque<PathBuf>,
    in_flight: HashSet<ThumbnailKey>,
    /// 行里（列表、大图、各栏）可见的。
    queued: VecDeque<ThumbnailRequest>,
    /// 预览要的（只读缓存）：先做，不受滚动暂停影响。
    preview_queued: VecDeque<ThumbnailRequest>,
    /// 两个队列的 key 镜像：视口每次滚动都会重算可见区间，靠它去重。
    queued_keys: HashSet<ThumbnailKey>,
    failed_until: HashMap<ThumbnailKey, Instant>,
    /// 正在滚动：行里的先不做，停下后按眼前的可见区间重新排。快速滚动时一闪而过的格子原来也排队，
    /// 而且滚走了也不清，按先来后到全做一遍。
    scrolling: bool,
}

impl SessionThumbnailState {
    pub(crate) fn new(cache_dir: PathBuf) -> Self {
        Self {
            cache_dir,
            ready: HashMap::new(),
            ready_order: VecDeque::new(),
            in_flight: HashSet::new(),
            queued: VecDeque::new(),
            preview_queued: VecDeque::new(),
            queued_keys: HashSet::new(),
            failed_until: HashMap::new(),
            scrolling: false,
        }
    }

    /// 在动：排着的行内请求全清掉、先不做（预览的留着）；停下：照常做（调用方随后按可见区间重排）。
    pub(super) fn note_scroll_motion(&mut self, motion: ScrollMotion) {
        self.scrolling = motion == ScrollMotion::Moving;
        if self.scrolling {
            for request in self.queued.drain(..) {
                self.queued_keys.remove(&request.key());
            }
        }
    }

    /// 换目录时清空在途与排队：迟到回信按 key 找不到在途记录即丢弃，
    /// 天然防止旧目录结果回填到新列表；ready/failed 保留（返回原目录
    /// 即时显示、失败不必立刻重试）。
    pub(crate) fn clear_pending(&mut self) {
        self.in_flight.clear();
        self.queued.clear();
        self.preview_queued.clear();
        self.queued_keys.clear();
    }

    /// 对可见条目索引区间内的图片行入队缺失请求。条目集由调用方给
    /// 出（列表 = 扁平行，多栏 = 栏内过滤条目），区间换算随视图模式
    /// 几何不同，由 view_mode/columns 子模块计算后传入；edge 是请求
    /// 档位（大图请求大边长）。
    fn enqueue_visible_entries(
        &mut self,
        rows: &[PickerRow],
        first: usize,
        last: usize,
        edge: u32,
        now: Instant,
    ) {
        self.enqueue_visible_range(
            rows.len(),
            |index| rows.get(index).map(|row| &row.entry),
            first,
            last,
            edge,
            now,
        );
    }

    /// 多栏变体：直接对栏内过滤条目入队（避免逐帧克隆整栏）。
    pub(super) fn enqueue_visible_lane_entries(
        &mut self,
        entries: &[DirectoryEntry],
        first: usize,
        last: usize,
        edge: u32,
        now: Instant,
    ) {
        self.enqueue_visible_range(
            entries.len(),
            |index| entries.get(index),
            first,
            last,
            edge,
            now,
        );
    }

    /// 可见区间入队的共享实现：条目经闭包按索引取（两种行模型共用
    /// 同一套缓存目录源拒绝/档位去重/backoff 规则）。
    fn enqueue_visible_range<'a>(
        &'a mut self,
        count: usize,
        entry_at: impl Fn(usize) -> Option<&'a DirectoryEntry>,
        first: usize,
        last: usize,
        edge: u32,
        now: Instant,
    ) {
        // 顺手清理过期 backoff：到期即可重试，不让表无界增长。
        self.failed_until.retain(|_, until| *until > now);
        let last = last.min(count.saturating_sub(1));
        for index in first..=last {
            let Some(entry) = entry_at(index) else {
                continue;
            };
            // 哪些条目有缩略图与主程序同一条规则（图片、视频、设了封面的文件夹）。
            let Some(request) = ThumbnailRequest::for_entry(entry, edge) else {
                continue;
            };
            if !self.can_cache(&request.source) {
                continue;
            }
            let key = request.key();
            let ready_covers_edge = self
                .ready
                .get(&request.source)
                .is_some_and(|(ready_edge, _)| *ready_edge >= edge);
            if ready_covers_edge || self.in_flight.contains(&key) || self.queued_keys.contains(&key)
            {
                continue;
            }
            if self.failed_until.contains_key(&key) {
                continue;
            }
            self.queued_keys.insert(key);
            self.queued.push_back(request);
        }
    }

    /// 出队补满并发额度：main 层在每条会话消息处理后调用；回信
    /// （ThumbnailReady）本身也走会话消息路径，处理完再 drain 即自然
    /// 补位，无需定时器。
    fn drain_due_requests(&mut self) -> Vec<DueThumbnail> {
        let mut drained = Vec::new();
        while self.in_flight.len() < MAX_IN_FLIGHT {
            let next = match self.preview_queued.pop_front() {
                Some(request) => Some(DueThumbnail::Preview(request)),
                None if self.scrolling => None,
                None => self.queued.pop_front().map(DueThumbnail::Row),
            };
            let Some(due) = next else {
                break;
            };
            let key = due.request().key();
            self.queued_keys.remove(&key);
            self.in_flight.insert(key);
            drained.push(due);
        }
        drained
    }

    /// 接受回信。key 已不在 in_flight（换目录清空后的迟到回信）则整体
    /// 丢弃，防串目录回填；返回是否产生了新的就绪缩略图。
    fn accept_thumbnail_outcome(
        &mut self,
        request: ThumbnailRequest,
        outcome: Result<Option<CachedThumbnail>, ThumbnailLoadFailed>,
        now: Instant,
    ) -> bool {
        let key = request.key();
        if !self.in_flight.remove(&key) {
            return false;
        }
        match outcome {
            // 只读缓存没有：不算失败，解完原图就有了。
            Ok(None) => false,
            Ok(Some(cached)) => {
                let edge = request.max_edge;
                let source = request.source;
                // 不降档：大档就绪后迟到的小档回信（切换视图前已在途）不覆盖。
                if self
                    .ready
                    .get(&source)
                    .is_some_and(|(ready_edge, _)| *ready_edge > edge)
                {
                    return false;
                }
                if let Some(position) = self.ready_order.iter().position(|path| path == &source) {
                    self.ready_order.remove(position);
                }
                self.ready_order.push_back(source.clone());
                self.ready.insert(source, (edge, cached));
                while self.ready.len() > READY_LIMIT {
                    let Some(evicted) = self.ready_order.pop_front() else {
                        break;
                    };
                    self.ready.remove(&evicted);
                }
                true
            }
            Err(_) => {
                self.failed_until.insert(key, now + FAILURE_BACKOFF);
                false
            }
        }
    }

    /// 源文件不在缓存目录里（不给缩略图做缩略图）。
    fn can_cache(&self, source: &Path) -> bool {
        !thumbnails::path_is_in_thumbnail_cache(&self.cache_dir, source)
    }

    fn ready_for(&self, source: &Path) -> Option<&CachedThumbnail> {
        self.ready.get(source).map(|(_, cached)| cached)
    }

    /// 预览档位缩略图入队（预览宿主专用，主软件 thumbnail_cache
    /// `enqueue_request(Purpose::Preview)` 的对齐物）：绕过行内入队的
    /// 可见区间与 128 档位约束；缓存目录源拒绝、key 去重、在途合并、
    /// 失败 backoff 与行内路径同规则。返回是否处于等待（在途/已排队/
    /// 新入队）——宿主以此决定 `pending_preview_thumbnail_display` 标记；
    /// backoff 或缓存目录源返回 false（不等缩略图，原图解码兜底）。
    fn enqueue_preview_request(&mut self, request: ThumbnailRequest) -> bool {
        if !self.can_cache(&request.source) {
            return false;
        }
        let key = request.key();
        if self.in_flight.contains(&key) || self.queued_keys.contains(&key) {
            return true;
        }
        if self.failed_until.contains_key(&key) {
            return false;
        }
        self.queued_keys.insert(key);
        self.preview_queued.push_back(request);
        true
    }
}

impl PickerSession {
    /// 交给 `report_scroll` 的「不用知道」的范围：缩略图按上次报告的位置上下各多排了
    /// `VISIBLE_MARGIN_ROWS` 行，挪出一半之前不用重排。还没有位置时每次变化都要知道。
    pub(crate) fn scroll_quiet(&self, region: SessionScrollRegion) -> Range<f32> {
        let Some(viewport) = self.scrollbar_viewport_for(&region) else {
            return 0.0..0.0;
        };
        let stride = match region {
            SessionScrollRegion::ColumnsLane(_) => {
                ColumnEntryGeometry::for_scale(COLUMNS_SCALE).entry_scroll_height
            }
            _ => self.view_stride(),
        };
        let reach = VISIBLE_MARGIN_ROWS as f32 / 2.0 * stride;
        viewport.offset_y - reach..viewport.offset_y + reach
    }

    /// 重算可见区间并入队缺失请求。无视口缓存（首帧探针未回）或
    /// 视口退化时不发请求，等滚动条布局回信触发。可见区间与请求档
    /// 位按视图模式计算：列表/大图用 List 视口；多栏逐栏用各自栏
    /// 视口（行内小缩略图同列表档位）。
    pub(crate) fn schedule_visible_thumbnails(&mut self) {
        // 看得见的条目也读扩展属性（标签、文件夹样式），同一个可见区间。
        let mut visible = Vec::new();
        if self.view_mode() == PickerViewMode::Columns {
            for lane in 0..self.columns_chain().len() {
                let viewport = self.scrollbar_viewport_for(&SessionScrollRegion::ColumnsLane(lane));
                let window = match viewport {
                    Some(viewport) => self.columns_visible_window(lane, &viewport),
                    None => self.shown.lane(lane, self.column_entry_count(lane)),
                };
                let Some((first, last)) = window else {
                    continue;
                };
                let entries: Vec<DirectoryEntry> =
                    self.column_entries_iter(lane).cloned().collect();
                visible.extend(entries.iter().skip(first).take(last + 1 - first).cloned());
                self.thumbnails.enqueue_visible_lane_entries(
                    &entries,
                    first,
                    last,
                    LIST_THUMBNAIL_EDGE,
                    Instant::now(),
                );
            }
            self.attribute_reads.want(visible);
            return;
        }
        let window = match self.scrollbar_viewport_for(&SessionScrollRegion::List) {
            Some(viewport) => self.visible_thumbnail_window(&viewport),
            None => self
                .shown
                .list(self.rows.len())
                .map(|(first, last)| (first, last, self.thumbnail_edge_for_view())),
        };
        let Some((first, last, edge)) = window else {
            return;
        };
        let rows: &[PickerRow] = &self.rows;
        self.thumbnails
            .enqueue_visible_entries(rows, first, last, edge, Instant::now());
        visible.extend(rows[first..=last].iter().map(|row| row.entry.clone()));
        self.attribute_reads.want(visible);
    }

    /// main 层入口：滚动停着时交出要读扩展属性的条目（滚动中一闪而过的不读，与缩略图同）。
    pub(crate) fn take_attribute_reads(&mut self) -> Vec<DirectoryEntry> {
        if self.thumbnails.scrolling {
            return Vec::new();
        }
        self.attribute_reads.take()
    }

    /// main 层入口：拿走已到并发额度的请求，逐个 Task::perform 发起。
    pub(crate) fn drain_pending_thumbnail_requests(&mut self) -> Vec<DueThumbnail> {
        self.thumbnails.drain_due_requests()
    }

    /// ThumbnailReady 回信处理：迟到回信由状态层按 in_flight 丢弃。
    pub(crate) fn accept_thumbnail_ready(
        &mut self,
        request: ThumbnailRequest,
        outcome: Result<Option<CachedThumbnail>, ThumbnailLoadFailed>,
    ) {
        self.thumbnails
            .accept_thumbnail_outcome(request, outcome, Instant::now());
    }

    /// 预览查询：这个源文件的缩略图就绪了没有。
    pub(crate) fn thumbnail_ready(&self, source: &Path) -> Option<&CachedThumbnail> {
        self.thumbnails.ready_for(source)
    }

    /// 行里这个条目的缩略图（文件夹的是它的封面图的）；没有就画图标。
    pub(crate) fn entry_thumbnail(&self, entry: &DirectoryEntry) -> Option<&CachedThumbnail> {
        let source = entry
            .folder_cover()
            .map_or(entry.path(), |cover| cover.path.as_path());
        self.thumbnails.ready_for(source)
    }

    /// 预览档位入队入口（预览宿主调用；main 层随后的 drain 照常发起）。
    pub(crate) fn enqueue_preview_thumbnail_request(&mut self, request: ThumbnailRequest) -> bool {
        self.thumbnails.enqueue_preview_request(request)
    }

    /// 按路径查目录条目元数据（预览宿主构造缩略图请求用；行序扫描与
    /// 主软件 entry_for_path 同为线性查找）。
    pub(crate) fn directory_entry_for_path(&self, path: &Path) -> Option<&DirectoryEntry> {
        self.rows
            .iter()
            .find(|row| row.entry.path() == path)
            .map(|row| &row.entry)
    }

    /// 缩略图磁盘缓存目录（main 层发起加载时使用；与主软件共享）。
    pub(crate) fn thumbnail_cache_dir(&self) -> &Path {
        &self.thumbnails.cache_dir
    }
}

#[cfg(test)]
#[path = "thumbnails/tests.rs"]
mod tests;
