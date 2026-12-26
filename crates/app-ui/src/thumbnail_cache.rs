use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bennu_ui_types::image;
use file_core::{DirectoryEntry, TransferConflictMetadata};
use thumbnails::{CachedThumbnail, ThumbnailKey, ThumbnailRequest, ThumbnailSourceMetadata};
use tondo_ui::ScrollMotion;

use crate::model::LocationKey;

pub(crate) const LIST_THUMBNAIL_EDGE: u32 = 96;
pub(crate) const COLUMN_THUMBNAIL_EDGE: u32 = 48;
pub(crate) const TRANSFER_CONFLICT_THUMBNAIL_EDGE: u32 = 96;
/// 规范最大一档；预览更大时先用它，再载原图。
pub(crate) const PREVIEW_THUMBNAIL_MAX_EDGE: u32 = thumbnails::LARGEST_THUMBNAIL_EDGE;

/// 内存就绪缩略图上限：Handle 仅持路径不驻留像素，2048 项内存成本可忽略。
const MAX_READY_THUMBNAILS: usize = 2048;
/// 解码并发跟随可用核数：IO+CPU 混合负载，限制在 2..=8 防止小核机器过载。
fn max_in_flight() -> usize {
    std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .clamp(2, 8)
}

const PREVIEW_IN_FLIGHT_EXTRA: usize = 1;

const FAILURE_BACKOFF: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThumbnailPurpose {
    List,
    Preview,
    TransferConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ThumbnailLoadPolicy {
    CacheOnly,
    LoadOrGenerate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ThumbnailPriority {
    Background,
    Visible,
    Focused,
    Preview,
}

#[derive(Debug, Clone)]
pub(crate) struct ThumbnailWork {
    pub(crate) request: ThumbnailRequest,
    pub(crate) purpose: ThumbnailPurpose,
    pub(crate) priority: ThumbnailPriority,
    pub(crate) load_policy: ThumbnailLoadPolicy,
    pub(crate) scope: Option<ThumbnailScope>,
}

impl ThumbnailWork {
    pub(crate) fn key(&self) -> ThumbnailKey {
        self.request.key()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ThumbnailLoadOutcome {
    pub(crate) work: ThumbnailWork,
    pub(crate) result: ThumbnailLoadResult,
}

#[derive(Debug, Clone)]
pub(crate) enum ThumbnailLoadResult {
    Ready(CachedThumbnail),
    CacheMiss,
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) struct ThumbnailHandleEntry {
    pub(crate) handle: image::Handle,
    /// 请求源路径：清出就绪表时据此从 `ready_sources` 里拿掉这一档。
    pub(crate) source: PathBuf,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) max_edge: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ColumnViewport {
    pub(crate) offset_y: f32,
    pub(crate) height: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ThumbnailScope {
    /// 一个窗格里一个位置（目录、分栏里的一栏、回收站）上可见的缩略图。
    PaneLocation { pane_id: u64, location: LocationKey },
}

/// 一个源文件在就绪表里的那一版和它各档的键。
#[derive(Debug)]
struct ReadySource {
    version: ThumbnailSourceMetadata,
    keys: Vec<ThumbnailKey>,
}

/// 没做成的一次。同样办法、更省的办法一阵子里再做一遍还是没有；更费的（查缓存没有的改成生成）照样可以。
#[derive(Debug)]
struct FailedLoad {
    at: Instant,
    policy: ThumbnailLoadPolicy,
}

#[derive(Debug)]
pub(crate) struct ThumbnailCache {
    cache_dir: PathBuf,
    ready: HashMap<ThumbnailKey, ThumbnailHandleEntry>,
    ready_order: VecDeque<ThumbnailKey>,
    /// 就绪表里每个源文件只留一版：同名文件换了内容，旧版各档不能再被认出来。目录重扫后大小、
    /// 修改时间补上之前的键认不出版本，预览挑最大一档时也不看版本，旧版留着就会先显示旧图。
    ready_sources: HashMap<PathBuf, ReadySource>,
    queued: HashMap<ThumbnailKey, ThumbnailWork>,
    queue_order: VecDeque<ThumbnailKey>,
    inflight: HashMap<ThumbnailKey, ThumbnailPurpose>,
    failures: HashMap<ThumbnailKey, FailedLoad>,
    /// `failures` 里的，先没做成的在前。
    failure_order: VecDeque<ThumbnailKey>,
    /// 正在滚动的位置：排着的缩略图先不开始做，停下再做。快速滚动时一闪而过的格子原来也排队解码，
    /// 2 万个图片的目录滚一会儿就占满几个核（2026-11-18 实测生成数是另一款文件管理器的 3 倍）。
    moving: HashSet<ThumbnailScope>,
}

impl ThumbnailCache {
    pub(crate) fn new(cache_dir: PathBuf) -> Self {
        Self {
            cache_dir,
            ready: HashMap::new(),
            ready_order: VecDeque::new(),
            ready_sources: HashMap::new(),
            queued: HashMap::new(),
            queue_order: VecDeque::new(),
            inflight: HashMap::new(),
            failures: HashMap::new(),
            failure_order: VecDeque::new(),
            moving: HashSet::new(),
        }
    }

    pub(crate) fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub(crate) fn enqueue_request(
        &mut self,
        request: ThumbnailRequest,
        purpose: ThumbnailPurpose,
        priority: ThumbnailPriority,
    ) -> bool {
        self.enqueue_request_with_scope(
            request,
            purpose,
            priority,
            ThumbnailLoadPolicy::LoadOrGenerate,
            None,
        )
    }

    /// 与 `enqueue_request` 同语义的 CacheOnly 变体：只读磁盘缓存不生成,
    /// 返回是否需要等待结果事件。
    pub(crate) fn enqueue_cached_request(
        &mut self,
        request: ThumbnailRequest,
        purpose: ThumbnailPurpose,
        priority: ThumbnailPriority,
    ) -> bool {
        self.enqueue_request_with_scope(
            request,
            purpose,
            priority,
            ThumbnailLoadPolicy::CacheOnly,
            None,
        )
    }

    pub(crate) fn enqueue_request_for_scope(
        &mut self,
        request: ThumbnailRequest,
        purpose: ThumbnailPurpose,
        priority: ThumbnailPriority,
        scope: ThumbnailScope,
    ) {
        self.enqueue_request_with_scope(
            request,
            purpose,
            priority,
            ThumbnailLoadPolicy::LoadOrGenerate,
            Some(scope),
        );
    }

    pub(crate) fn enqueue_cached_request_for_scope(
        &mut self,
        request: ThumbnailRequest,
        purpose: ThumbnailPurpose,
        priority: ThumbnailPriority,
        scope: ThumbnailScope,
    ) {
        self.enqueue_request_with_scope(
            request,
            purpose,
            priority,
            ThumbnailLoadPolicy::CacheOnly,
            Some(scope),
        );
    }

    pub(crate) fn note_scroll_motion(&mut self, scope: ThumbnailScope, motion: ScrollMotion) {
        match motion {
            ScrollMotion::Moving => {
                self.moving.insert(scope);
            }
            ScrollMotion::Resting => {
                self.moving.remove(&scope);
            }
        }
    }

    /// 这个位置正在滚动：一闪而过的条目先不做（缩略图、标签）。
    pub(crate) fn is_moving(&self, scope: &ThumbnailScope) -> bool {
        self.moving.contains(scope)
    }

    pub(crate) fn prune_scope_except(&mut self, scope: &ThumbnailScope, keep: &[ThumbnailKey]) {
        self.queued.retain(|key, work| {
            work.scope.as_ref() != Some(scope) || keep.iter().any(|keep_key| keep_key == key)
        });
        self.queue_order.retain(|key| self.queued.contains_key(key));
    }

    pub(crate) fn retain_queued_work(&mut self, mut keep_work: impl FnMut(&ThumbnailWork) -> bool) {
        self.queued.retain(|_, work| keep_work(work));
        self.queue_order.retain(|key| self.queued.contains_key(key));
    }

    fn enqueue_request_with_scope(
        &mut self,
        request: ThumbnailRequest,
        purpose: ThumbnailPurpose,
        priority: ThumbnailPriority,
        load_policy: ThumbnailLoadPolicy,
        scope: Option<ThumbnailScope>,
    ) -> bool {
        if !self.can_cache(&request) {
            return false;
        }
        let key = request.key();
        if !self.thumbnail_can_be_queued(&key, purpose, load_policy) {
            return self.inflight.get(&key) == Some(&ThumbnailPurpose::Preview);
        }

        let work = ThumbnailWork {
            request,
            purpose,
            priority,
            load_policy,
            scope,
        };
        if let Some(existing) = self.queued.get_mut(&key) {
            if existing.priority < priority || existing.load_policy < load_policy {
                // 悬停、选中的提级不带位置：留着原来的，滚动暂停、换位置清队列才管得到它。
                let scope = work.scope.or(existing.scope.take());
                *existing = ThumbnailWork { scope, ..work };
            } else if existing.scope.is_none() {
                existing.scope = work.scope;
            }
            return true;
        }

        self.queued.insert(key.clone(), work);
        self.queue_order.push_back(key);
        true
    }

    pub(crate) fn take_next_batch(&mut self) -> Vec<ThumbnailWork> {
        if self.queued.is_empty() {
            return Vec::new();
        }

        let mut works = Vec::new();
        let available = max_in_flight().saturating_sub(self.inflight.len());
        for _ in 0..available {
            let Some(work) = self.take_highest_priority_work() else {
                break;
            };
            works.push(work);
        }
        if self.preview_extra_slot_is_available() {
            if let Some(work) = self.take_highest_priority_preview_work() {
                works.push(work);
            }
        }
        works
    }

    pub(crate) fn finish(&mut self, key: &ThumbnailKey) {
        self.inflight.remove(key);
    }

    #[cfg(test)]
    pub(crate) fn is_in_flight(&self, key: &ThumbnailKey) -> bool {
        self.inflight.contains_key(key)
    }

    pub(crate) fn insert_ready(
        &mut self,
        thumbnail: CachedThumbnail,
        max_edge: u32,
    ) -> ThumbnailHandleEntry {
        let key = thumbnail.key.clone();
        let entry = ThumbnailHandleEntry {
            handle: thumbnail.image_handle(),
            source: thumbnail.source.clone(),
            width: thumbnail.width,
            height: thumbnail.height,
            max_edge,
        };

        let source = self
            .ready_sources
            .entry(thumbnail.source)
            .or_insert_with(|| ReadySource {
                version: thumbnail.source_version,
                keys: Vec::new(),
            });
        let stale_keys = if source.version == thumbnail.source_version {
            Vec::new()
        } else {
            source.version = thumbnail.source_version;
            std::mem::take(&mut source.keys)
        };
        if !source.keys.contains(&key) {
            source.keys.push(key.clone());
        }
        self.forget_ready_keys(&stale_keys);

        self.ready.insert(key.clone(), entry.clone());
        self.ready_order.retain(|ready_key| ready_key != &key);
        self.ready_order.push_back(key);
        self.trim_ready_cache();
        entry
    }

    /// 磁盘上这个文件变了（删掉、改名走、换了内容）：新的一版读到之前，旧版各档都不再拿出来。
    pub(crate) fn forget_source(&mut self, source: &Path) {
        if let Some(source) = self.ready_sources.remove(source) {
            self.forget_ready_keys(&source.keys);
        }
    }

    fn forget_ready_keys(&mut self, keys: &[ThumbnailKey]) {
        if keys.is_empty() {
            return;
        }
        for key in keys {
            self.ready.remove(key);
        }
        self.ready_order.retain(|key| !keys.contains(key));
    }

    pub(crate) fn ready_for_entry(
        &self,
        entry: &DirectoryEntry,
        max_edge: u32,
    ) -> Option<&ThumbnailHandleEntry> {
        let request = ThumbnailRequest::for_entry(entry, max_edge)?;
        if !self.can_cache(&request) {
            return None;
        }
        self.ready.get(&request.key())
    }

    /// 条目现在这一版已经做好的各档，不管要的是多大。
    pub(crate) fn ready_sizes_for_entry<'c>(
        &'c self,
        entry: &DirectoryEntry,
    ) -> impl Iterator<Item = &'c ThumbnailHandleEntry> {
        // 档位只进键，认是不是同一版用不着它。
        ThumbnailRequest::for_entry(entry, LIST_THUMBNAIL_EDGE)
            .and_then(|request| {
                let source = self.ready_sources.get(&request.source)?;
                (source.version == request.metadata).then_some(&source.keys)
            })
            .into_iter()
            .flatten()
            .filter_map(|key| self.ready.get(key))
    }

    pub(crate) fn ready_for_request(
        &self,
        request: &ThumbnailRequest,
    ) -> Option<&ThumbnailHandleEntry> {
        self.ready.get(&request.key())
    }

    /// 同一源路径下已就绪的最大尺寸缩略图（不限请求档位）：
    /// 预览会话用它把列表阶段已生成的缩略图直接抬上屏。
    pub(crate) fn largest_ready_for_source(&self, source: &Path) -> Option<&ThumbnailHandleEntry> {
        self.ready_sources
            .get(source)?
            .keys
            .iter()
            .filter_map(|key| self.ready.get(key))
            .max_by_key(|entry| entry.max_edge)
    }

    /// 这样做没做成：查缓存没有的也算。
    pub(crate) fn mark_failure(&mut self, key: ThumbnailKey, policy: ThumbnailLoadPolicy) {
        let at = Instant::now();
        self.sweep_expired_failures(at);
        self.failures.insert(key.clone(), FailedLoad { at, policy });
        self.failure_order.push_back(key);
    }

    fn thumbnail_can_be_queued(
        &self,
        key: &ThumbnailKey,
        purpose: ThumbnailPurpose,
        policy: ThumbnailLoadPolicy,
    ) -> bool {
        // 预览打开一次才问一次，解完原图会顺手存一份：上次没有，这次可能就有了。
        let opened_again =
            purpose == ThumbnailPurpose::Preview && policy == ThumbnailLoadPolicy::CacheOnly;
        let failed = !opened_again
            && self.failures.get(key).is_some_and(|failed| {
                failed.policy >= policy && failed.at.elapsed() <= FAILURE_BACKOFF
            });
        !failed && !self.ready.contains_key(key) && !self.inflight.contains_key(key)
    }

    /// 源文件不在缓存目录里（不给缩略图做缩略图）。
    fn can_cache(&self, request: &ThumbnailRequest) -> bool {
        !thumbnails::path_is_in_thumbnail_cache(&self.cache_dir, &request.source)
    }

    fn take_highest_priority_work(&mut self) -> Option<ThumbnailWork> {
        self.take_highest_priority_work_matching(|_| true)
    }

    fn take_highest_priority_preview_work(&mut self) -> Option<ThumbnailWork> {
        self.take_highest_priority_work_matching(|work| work.purpose == ThumbnailPurpose::Preview)
    }

    fn take_highest_priority_work_matching(
        &mut self,
        accepts_work: impl FnMut(&ThumbnailWork) -> bool,
    ) -> Option<ThumbnailWork> {
        let key = self.pop_highest_priority_key_matching(accepts_work)?;
        self.start_thumbnail_work(key)
    }

    fn start_thumbnail_work(&mut self, key: ThumbnailKey) -> Option<ThumbnailWork> {
        let work = self.queued.remove(&key)?;
        self.inflight.insert(key, work.purpose);
        Some(work)
    }

    fn pop_highest_priority_key_matching(
        &mut self,
        mut accepts_work: impl FnMut(&ThumbnailWork) -> bool,
    ) -> Option<ThumbnailKey> {
        let mut best_index = None;
        let mut best_priority = ThumbnailPriority::Background;

        for (index, key) in self.queue_order.iter().enumerate() {
            let Some(work) = self.queued.get(key) else {
                continue;
            };
            if !accepts_work(work)
                || work
                    .scope
                    .as_ref()
                    .is_some_and(|scope| self.moving.contains(scope))
            {
                continue;
            }
            if best_index.is_none() || work.priority > best_priority {
                best_index = Some(index);
                best_priority = work.priority;
            }
        }

        let index = best_index?;
        self.queue_order.remove(index)
    }

    fn preview_extra_slot_is_available(&self) -> bool {
        self.inflight.len() >= max_in_flight()
            && self
                .inflight
                .values()
                .filter(|purpose| **purpose == ThumbnailPurpose::Preview)
                .count()
                < PREVIEW_IN_FLIGHT_EXTRA
    }

    fn trim_ready_cache(&mut self) {
        while self.ready.len() > MAX_READY_THUMBNAILS {
            let Some(key) = self.ready_order.pop_front() else {
                break;
            };
            let entry = self
                .ready
                .remove(&key)
                .expect("ready_order lists exactly the ready keys");
            let source = self
                .ready_sources
                .get_mut(&entry.source)
                .expect("every ready key is listed under its source");
            source.keys.retain(|source_key| source_key != &key);
            if source.keys.is_empty() {
                self.ready_sources.remove(&entry.source);
            }
        }
    }

    /// 失败表最多留一个退避周期内的：滚过去的不能越攒越多。
    fn sweep_expired_failures(&mut self, now: Instant) {
        while let Some(oldest) = self.failure_order.front() {
            let active = self
                .failures
                .get(oldest)
                .is_some_and(|failed| now.duration_since(failed.at) <= FAILURE_BACKOFF);
            if active {
                break;
            }
            self.failures.remove(oldest);
            self.failure_order.pop_front();
        }
    }
}

pub(crate) fn request_for_transfer_conflict_path(
    path: &Path,
    metadata: &TransferConflictMetadata,
    max_edge: u32,
) -> Option<ThumbnailRequest> {
    if metadata.is_directory
        || !thumbnails::is_supported_thumbnail_media(file_core::media_by_name(path))
    {
        return None;
    }

    Some(ThumbnailRequest::new(
        path,
        ThumbnailSourceMetadata {
            len: metadata.len,
            modified: metadata.modified,
        },
        max_edge,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_only_work_dispatches_with_its_policy_intact() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        let request = thumbnail_request("photo.png", 1);

        let waits = cache.enqueue_cached_request(
            request.clone(),
            ThumbnailPurpose::Preview,
            ThumbnailPriority::Preview,
        );
        assert!(waits);

        // 派发链路不得改写 CacheOnly:该策略保证只读磁盘缓存,零解码。
        let batch = cache.take_next_batch();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].load_policy, ThumbnailLoadPolicy::CacheOnly);
        assert_eq!(batch[0].request, request);
    }

    fn thumbnail_request(file_name: &str, len: u64) -> ThumbnailRequest {
        ThumbnailRequest::new(
            PathBuf::from(file_name),
            ThumbnailSourceMetadata {
                len,
                modified: None,
            },
            LIST_THUMBNAIL_EDGE,
        )
    }

    #[test]
    fn preview_work_uses_extra_slot_when_list_work_fills_normal_slots() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        for index in 0..max_in_flight() {
            cache.enqueue_request(
                thumbnail_request(&format!("list-{index}.png"), index as u64),
                ThumbnailPurpose::List,
                ThumbnailPriority::Focused,
            );
        }

        let first_batch = cache.take_next_batch();

        assert_eq!(first_batch.len(), max_in_flight());
        assert!(first_batch
            .iter()
            .all(|work| work.purpose == ThumbnailPurpose::List));

        let preview_request = thumbnail_request("preview.png", 3);
        cache.enqueue_request(
            preview_request.clone(),
            ThumbnailPurpose::Preview,
            ThumbnailPriority::Preview,
        );

        let preview_batch = cache.take_next_batch();

        assert_eq!(preview_batch.len(), PREVIEW_IN_FLIGHT_EXTRA);
        assert_eq!(preview_batch[0].purpose, ThumbnailPurpose::Preview);
        assert_eq!(preview_batch[0].request, preview_request);
    }

    #[test]
    fn preview_extra_slot_allows_only_one_preview_work() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        for index in 0..max_in_flight() {
            cache.enqueue_request(
                thumbnail_request(&format!("list-{index}.png"), index as u64),
                ThumbnailPurpose::List,
                ThumbnailPriority::Focused,
            );
        }
        assert_eq!(cache.take_next_batch().len(), max_in_flight());

        cache.enqueue_request(
            thumbnail_request("preview-a.png", 3),
            ThumbnailPurpose::Preview,
            ThumbnailPriority::Preview,
        );
        assert_eq!(cache.take_next_batch().len(), PREVIEW_IN_FLIGHT_EXTRA);

        cache.enqueue_request(
            thumbnail_request("preview-b.png", 4),
            ThumbnailPurpose::Preview,
            ThumbnailPriority::Preview,
        );

        assert!(cache.take_next_batch().is_empty());
    }

    #[test]
    fn pruning_scope_removes_only_stale_queued_work() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        let scope = ThumbnailScope::PaneLocation {
            pane_id: 1,
            location: LocationKey::Directory(PathBuf::from("/workspace")),
        };
        let kept_request = thumbnail_request("kept.png", 1);
        let stale_request = thumbnail_request("stale.png", 2);
        let preview_request = thumbnail_request("preview.png", 3);

        cache.enqueue_request_for_scope(
            kept_request.clone(),
            ThumbnailPurpose::List,
            ThumbnailPriority::Visible,
            scope.clone(),
        );
        cache.enqueue_request_for_scope(
            stale_request,
            ThumbnailPurpose::List,
            ThumbnailPriority::Visible,
            scope.clone(),
        );
        cache.enqueue_request(
            preview_request.clone(),
            ThumbnailPurpose::Preview,
            ThumbnailPriority::Preview,
        );

        cache.prune_scope_except(&scope, &[kept_request.key()]);

        let batch = cache.take_next_batch();
        let sources = batch
            .into_iter()
            .map(|work| work.request.source)
            .collect::<Vec<_>>();
        assert!(sources.contains(&kept_request.source));
        assert!(sources.contains(&preview_request.source));
        assert!(!sources.contains(&PathBuf::from("stale.png")));
    }

    /// 滚动中的位置排着的缩略图不开始做（别的位置、预览照常），停下后从可见的做起；悬停提级的
    /// 不带位置，也跟着原来的位置一起暂停。
    #[test]
    fn work_of_a_scrolling_location_waits_until_it_rests() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        let scrolling = ThumbnailScope::PaneLocation {
            pane_id: 1,
            location: LocationKey::Directory(PathBuf::from("/workspace")),
        };
        let other = ThumbnailScope::PaneLocation {
            pane_id: 2,
            location: LocationKey::Directory(PathBuf::from("/elsewhere")),
        };
        let flying_past = thumbnail_request("flying-past.png", 1);
        let hovered = thumbnail_request("hovered.png", 2);
        let elsewhere = thumbnail_request("elsewhere.png", 3);
        let preview = thumbnail_request("preview.png", 4);
        for request in [&flying_past, &hovered] {
            cache.enqueue_request_for_scope(
                request.clone(),
                ThumbnailPurpose::List,
                ThumbnailPriority::Visible,
                scrolling.clone(),
            );
        }
        cache.enqueue_request(
            hovered.clone(),
            ThumbnailPurpose::List,
            ThumbnailPriority::Focused,
        );
        cache.enqueue_request_for_scope(
            elsewhere.clone(),
            ThumbnailPurpose::List,
            ThumbnailPriority::Visible,
            other,
        );
        cache.enqueue_request(
            preview.clone(),
            ThumbnailPurpose::Preview,
            ThumbnailPriority::Preview,
        );

        cache.note_scroll_motion(scrolling.clone(), ScrollMotion::Moving);
        let batch = cache.take_next_batch();
        let started = batch
            .iter()
            .map(|work| work.request.source.clone())
            .collect::<Vec<_>>();
        assert_eq!(started.len(), 2);
        assert!(started.contains(&elsewhere.source));
        assert!(started.contains(&preview.source));
        // 双核机器上同时只解两张：先解完的腾出名额，停下的位置才轮得上。
        for work in &batch {
            cache.finish(&work.key());
        }

        cache.note_scroll_motion(scrolling, ScrollMotion::Resting);
        let started = cache
            .take_next_batch()
            .into_iter()
            .map(|work| work.request.source)
            .collect::<Vec<_>>();
        assert_eq!(started, [hovered.source, flying_past.source]);
    }

    /// 换了看法要的是另一档：同一版做好的各档都拿得出来先画着；文件换了内容，旧版的一张也不拿。
    #[test]
    fn every_ready_size_of_the_current_version_is_at_hand() {
        let photo = |len| {
            DirectoryEntry::new(
                PathBuf::from("/w/photo.png"),
                file_core::FileKind::File,
                file_core::EntryMetadata {
                    len,
                    ..Default::default()
                },
                false,
            )
        };
        let mut cache = ThumbnailCache::new(PathBuf::from("/cache"));
        for edge in [48, LIST_THUMBNAIL_EDGE * 4] {
            let request = ThumbnailRequest::for_entry(&photo(1), edge).unwrap();
            cache.insert_ready(
                CachedThumbnail {
                    key: request.key(),
                    source: request.source.clone(),
                    output: PathBuf::from("/cache/photo.png"),
                    width: edge,
                    height: edge,
                    cache_hit: false,
                    source_version: request.metadata,
                },
                edge,
            );
        }

        assert_eq!(cache.ready_sizes_for_entry(&photo(1)).count(), 2);
        assert_eq!(cache.ready_sizes_for_entry(&photo(2)).count(), 0);
    }

    #[test]
    fn queue_rejects_sources_inside_thumbnail_cache_dir() {
        let mut cache = ThumbnailCache::new(PathBuf::from("/cache/thumbnails"));
        cache.enqueue_request(
            thumbnail_request("/cache/thumbnails/generated.png", 1),
            ThumbnailPurpose::List,
            ThumbnailPriority::Visible,
        );
        cache.enqueue_request(
            thumbnail_request("/cache/thumbnails/nested/generated.png", 2),
            ThumbnailPurpose::List,
            ThumbnailPriority::Visible,
        );
        let sibling_request = thumbnail_request("/cache/thumbnails-extra/photo.png", 3);
        cache.enqueue_request(
            sibling_request.clone(),
            ThumbnailPurpose::List,
            ThumbnailPriority::Visible,
        );

        let batch = cache.take_next_batch();

        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].request, sibling_request);
    }

    #[test]
    fn ready_cache_trims_oldest_entries() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        let first_request = thumbnail_request("image-0.png", 0);
        let second_request = thumbnail_request("image-1.png", 1);
        let newest_request = thumbnail_request("image-newest.png", 9999);

        for index in 0..MAX_READY_THUMBNAILS {
            let request = thumbnail_request(&format!("image-{index}.png"), index as u64);
            cache.insert_ready(cached_thumbnail_for_request(&request), LIST_THUMBNAIL_EDGE);
        }
        cache.insert_ready(
            cached_thumbnail_for_request(&newest_request),
            LIST_THUMBNAIL_EDGE,
        );

        assert_eq!(cache.ready.len(), MAX_READY_THUMBNAILS);
        assert!(cache.ready_for_request(&first_request).is_none());
        assert!(cache.ready_for_request(&second_request).is_some());
        assert!(cache.ready_for_request(&newest_request).is_some());
    }

    /// 每个源文件只留一版：读到新一版时旧版各档（含大小、修改时间还没补上时的键）都拿不出来，
    /// 同一版换个键来要照常留着。
    #[test]
    fn a_new_version_of_a_source_replaces_every_size_of_the_old_one() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        let source = PathBuf::from("photo.png");
        let old_version = ThumbnailSourceMetadata {
            len: 1,
            modified: Some(std::time::UNIX_EPOCH + Duration::from_secs(1)),
        };
        let unknown = ThumbnailSourceMetadata {
            len: 0,
            modified: None,
        };
        let new_version = ThumbnailSourceMetadata {
            len: 2,
            modified: Some(std::time::UNIX_EPOCH + Duration::from_secs(2)),
        };
        let pending = ThumbnailRequest::new(&source, unknown, LIST_THUMBNAIL_EDGE);
        let old_list = ThumbnailRequest::new(&source, old_version, LIST_THUMBNAIL_EDGE);
        let old_preview = ThumbnailRequest::new(&source, old_version, PREVIEW_THUMBNAIL_MAX_EDGE);
        for request in [&pending, &old_list, &old_preview] {
            cache.insert_ready(thumbnail_depicting(request, old_version), request.max_edge);
        }
        assert!(cache.ready_for_request(&pending).is_some());
        assert_eq!(
            cache.largest_ready_for_source(&source).unwrap().max_edge,
            PREVIEW_THUMBNAIL_MAX_EDGE
        );

        let new_list = ThumbnailRequest::new(&source, new_version, LIST_THUMBNAIL_EDGE);
        cache.insert_ready(
            thumbnail_depicting(&new_list, new_version),
            LIST_THUMBNAIL_EDGE,
        );

        for stale in [&pending, &old_list, &old_preview] {
            assert!(cache.ready_for_request(stale).is_none());
        }
        assert_eq!(
            cache.largest_ready_for_source(&source).unwrap().max_edge,
            LIST_THUMBNAIL_EDGE
        );
        assert_eq!(cache.ready.len(), 1);
        assert_eq!(cache.ready_order.len(), 1);
    }

    #[test]
    fn forgetting_a_source_drops_all_its_sizes_only() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        let changed = thumbnail_request("changed.png", 1);
        let changed_preview = ThumbnailRequest::new(
            &changed.source,
            changed.metadata,
            PREVIEW_THUMBNAIL_MAX_EDGE,
        );
        let untouched = thumbnail_request("untouched.png", 2);
        for request in [&changed, &changed_preview, &untouched] {
            cache.insert_ready(cached_thumbnail_for_request(request), request.max_edge);
        }

        cache.forget_source(&changed.source);

        assert!(cache.largest_ready_for_source(&changed.source).is_none());
        assert!(cache.ready_for_request(&changed_preview).is_none());
        assert!(cache.ready_for_request(&untouched).is_some());
        assert_eq!(cache.ready_order.len(), 1);
    }

    #[test]
    fn failure_entries_expire_after_backoff_window() {
        let mut cache = ThumbnailCache::new(PathBuf::from("cache"));
        let key = thumbnail_request("broken.png", 1).key();
        cache.mark_failure(key.clone(), ThumbnailLoadPolicy::LoadOrGenerate);

        // 退避期内保留；退避期过后必须被清扫，失败表不允许无限累积。
        cache.sweep_expired_failures(Instant::now());
        assert!(cache.failures.contains_key(&key));

        cache.sweep_expired_failures(Instant::now() + FAILURE_BACKOFF);
        assert!(!cache.failures.contains_key(&key));
        assert!(cache.failure_order.is_empty());
    }

    fn thumbnail_depicting(
        request: &ThumbnailRequest,
        version: ThumbnailSourceMetadata,
    ) -> CachedThumbnail {
        CachedThumbnail {
            source_version: version,
            ..cached_thumbnail_for_request(request)
        }
    }

    fn cached_thumbnail_for_request(request: &ThumbnailRequest) -> CachedThumbnail {
        CachedThumbnail {
            key: request.key(),
            source: request.source.clone(),
            output: PathBuf::from(format!("{}.thumb.png", request.key().as_str())),
            width: LIST_THUMBNAIL_EDGE,
            height: LIST_THUMBNAIL_EDGE,
            cache_hit: true,
            source_version: request.metadata,
        }
    }
}
