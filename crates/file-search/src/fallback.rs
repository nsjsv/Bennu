//! 文件夹不在索引里、或者搜索服务没开时，当场走一遍目录树，找名字对得上的。

use std::cmp::Ordering;
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{self, AtomicBool};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rayon::{Scope, ThreadPoolBuilder};
use tokio_util::sync::CancellationToken;

use crate::config::SearchExcludeRules;
use crate::error::{SearchError, SearchResult};
use crate::filesystem::{
    display_name, ensure_not_cancelled, file_time_ms, FilesystemEntry, FilesystemObservation,
    LocalFilesystemBoundary, LocalTreeWalker, TraversalDepth, TraversalEvent,
};
use crate::filter_semantics::{EntryFacts, ResolvedFilters};
use crate::mime::{type_for_name_only, MimeDatabase};
use crate::model::{
    MatchSource, SearchFileKind, SearchHit, SearchMatchMode, SearchQuery, SearchScope,
};
use crate::similar_names::SimilarNames;
use crate::text_matching::{normalize_search_text, SearchTerms};

/// 攒这么久交一次，头一批也等。多数树到这时已经扫完，按路径排好一次给出来，几个线程谁先谁后看不出来；扫不完的，
/// 收的一头也不用为零零碎碎的每一小批重排一遍。
const BATCH_WAIT: Duration = Duration::from_millis(100);

/// 一批到这么多就不等时间了：什么名字都对得上时，这么一会儿能找出几十万条。
const FULL_BATCH: usize = 5000;

/// 再多快不了，只是更费 CPU（85 万项的树：8 个线程 0.37 秒，16 个 0.49 秒），也给界面留几个核。
const MOST_THREADS: usize = 8;

/// 找到了还没收走的最多这么多，再多的线程停下等：界面忙着时不在这里越攒越多。
const HITS_WAITING: usize = 1024;

/// 名字怎么算对上。
enum NameRule {
    Terms(SearchTerms),
    Regex(regex::Regex),
}

impl NameRule {
    fn matches(&self, name: &str) -> bool {
        match self {
            Self::Terms(terms) => terms.find_name(&normalize_search_text(name)),
            // 正则自行处理大小写折叠，匹配原名。
            Self::Regex(regex) => regex.is_match(name),
        }
    }
}

/// 一个线程顺带留着的、名字差不多的条目：整棵树扫完了一条真对上的都没有才交。
struct SimilarHits {
    names: SimilarNames,
    hits: Vec<SearchHit>,
}

/// 当场遍历目录树找名字对得上的条目，按批交出去，整棵扫完才停（或被取消）：和用户在别的文件管理器里
/// 递归搜一样，结果是全的。一批里按路径排。要多少由收的一头定：`emit_batch` 回 `Break` 就不再找。
pub fn search_directory_fallback(
    query: &SearchQuery,
    rules: &SearchExcludeRules,
    cancellation: &CancellationToken,
    mut emit_batch: impl FnMut(Vec<SearchHit>) -> ControlFlow<()>,
) -> SearchResult<()> {
    let SearchScope::Directory(root) = &query.scope else {
        return Err(SearchError::InvalidQuery(
            "directory fallback requires a directory scope".to_owned(),
        ));
    };
    if query.cursor.is_some() {
        return Err(SearchError::InvalidQuery(
            "directory fallback does not accept a cursor".to_owned(),
        ));
    }

    ensure_not_cancelled(cancellation)?;
    let boundary = LocalFilesystemBoundary::observe(root, rules)?.or_error()?;
    let threads = scanning_threads();
    let scan = TreeScan::new(query, &boundary, threads, cancellation.child_token())?;
    let top = boundary
        .walk_root(TraversalDepth::DirectChildren, &scan.stop)?
        .or_error()?;
    let pool = ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|index| format!("bennu-search-{index}"))
        .build()
        .map_err(|error| SearchError::WorkerFailed(error.to_string()))?;
    let (found, hits) = mpsc::sync_channel(HITS_WAITING);
    let wants_more = pool.in_place_scope(|scope| {
        // 这里一结束（收够了、出错、被取消），还在扫的都停。
        let _stop = scan.stop.clone().drop_guard();
        scope.spawn(|scope| scan.scan_layer(scope, top, found));
        hand_over(hits, cancellation, &mut emit_batch)
    })?;
    if wants_more.is_continue() {
        let similar = scan.similar_hits();
        if !similar.is_empty() {
            // 已经扫完了，要不要接着找都一样。
            let _ = emit_batch(similar);
        }
    }
    Ok(())
}

fn scanning_threads() -> usize {
    // 问不出有几个核时，一个线程也扫得完。
    let cores = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    cores.min(MOST_THREADS)
}

/// 收几个线程找到的，攒成批交出去，到扫完为止。回 `Break`：收的一头不要了。
fn hand_over(
    found: Receiver<SearchResult<SearchHit>>,
    cancellation: &CancellationToken,
    emit_batch: &mut impl FnMut(Vec<SearchHit>) -> ControlFlow<()>,
) -> SearchResult<ControlFlow<()>> {
    let mut batch = Vec::new();
    let mut due = Instant::now() + BATCH_WAIT;
    loop {
        // 手上什么都没有时，不用到点醒一次。
        let next = match batch.is_empty() {
            true => found.recv().map_err(RecvTimeoutError::from),
            false => found.recv_timeout(due.saturating_duration_since(Instant::now())),
        };
        let finished = match next {
            Ok(hit) => {
                batch.push(hit?);
                false
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => true,
        };
        let is_due = finished || batch.len() >= FULL_BATCH || Instant::now() >= due;
        if is_due && !batch.is_empty() {
            ensure_not_cancelled(cancellation)?;
            batch.sort_unstable_by(|left: &SearchHit, right| left.path.cmp(&right.path));
            if emit_batch(std::mem::take(&mut batch)).is_break() {
                return Ok(ControlFlow::Break(()));
            }
            due = Instant::now() + BATCH_WAIT;
        }
        if finished {
            ensure_not_cancelled(cancellation)?;
            return Ok(ControlFlow::Continue(()));
        }
    }
}

/// 一次扫描里几个线程都看着的。一个线程一次走一个文件夹的一层，里面的子文件夹各派一份活，谁空着谁领。
struct TreeScan<'a> {
    boundary: &'a LocalFilesystemBoundary,
    recursive: bool,
    name_rule: NameRule,
    found_by_name: MatchSource,
    types: Arc<MimeDatabase>,
    filters: ResolvedFilters<'a>,
    /// 每个线程一份，只有它自己锁；不猜名字时是空的。
    similar: Vec<Mutex<SimilarHits>>,
    /// 有真对上的了，猜的就不要了。
    matched: AtomicBool,
    stop: CancellationToken,
}

impl<'a> TreeScan<'a> {
    fn new(
        query: &'a SearchQuery,
        boundary: &'a LocalFilesystemBoundary,
        threads: usize,
        stop: CancellationToken,
    ) -> SearchResult<Self> {
        let terms = SearchTerms::parse(&query.terms);
        let found_by_name = match terms.is_empty() {
            true => MatchSource::Metadata,
            false => MatchSource::Name,
        };
        let similar = match query.match_mode {
            SearchMatchMode::PlainOrSimilar => (0..threads)
                .filter_map(|_| SimilarNames::new(&terms))
                .map(|names| {
                    Mutex::new(SimilarHits {
                        names,
                        hits: Vec::new(),
                    })
                })
                .collect(),
            SearchMatchMode::Plain | SearchMatchMode::Regex => Vec::new(),
        };
        let name_rule = match query.match_mode {
            SearchMatchMode::Plain | SearchMatchMode::PlainOrSimilar => NameRule::Terms(terms),
            SearchMatchMode::Regex => NameRule::Regex(query.match_mode.name_regex(&query.terms)?),
        };
        let types = MimeDatabase::system();
        Ok(Self {
            boundary,
            recursive: query.recursive,
            name_rule,
            found_by_name,
            filters: query.filters.resolve(&types),
            types,
            similar,
            matched: AtomicBool::new(false),
            stop,
        })
    }

    fn scan_folder<'scope>(
        &'scope self,
        scope: &Scope<'scope>,
        folder: &Path,
        found: SyncSender<SearchResult<SearchHit>>,
    ) {
        // 每个文件夹一个子令牌：看有没有取消要上锁，几个线程每个条目都去锁同一个就互相等。
        let stop = self.stop.child_token();
        match self.boundary.walk_listed_folder(folder, &stop) {
            FilesystemObservation::Complete(layer) => self.scan_layer(scope, layer, found),
            // 进不去的、刚没了的：里面的不找，别处照样。
            FilesystemObservation::Inaccessible { .. }
            | FilesystemObservation::Missing { .. }
            | FilesystemObservation::PolicyExcluded { .. }
            | FilesystemObservation::DelegatedToNestedRoot { .. } => {}
        }
    }

    fn scan_layer<'scope>(
        &'scope self,
        scope: &Scope<'scope>,
        mut layer: LocalTreeWalker,
        found: SyncSender<SearchResult<SearchHit>>,
    ) {
        let thread = rayon::current_thread_index().expect("只在扫描的那几个线程里走");
        let mut similar = self
            .similar
            .get(thread)
            .map(|own| own.lock().expect("恐慌时整个程序就退了"));
        loop {
            if self.matched.load(atomic::Ordering::Relaxed) {
                similar = None;
            }
            // 名字对不上的文件不看磁盘；目录照样交出来，往下走，名字在下面比。
            let event = layer.next_event_keeping(|name| {
                let name = name.to_string_lossy();
                self.name_rule.matches(&name)
                    || similar
                        .as_mut()
                        .is_some_and(|similar| similar.names.score(&name).is_some())
            });
            let entry = match event {
                Ok(Some(TraversalEvent::Entry(entry))) => entry,
                Ok(Some(TraversalEvent::Observation(_))) => continue,
                Ok(None) => return,
                Err(error) => return hand_in(&found, Err(error)),
            };
            if self.recursive && self.boundary.continues_into(&entry) {
                let (folder, found) = (entry.path().to_path_buf(), found.clone());
                scope.spawn(move |scope| self.scan_folder(scope, &folder, found));
            }
            let name = display_name(entry.path());
            if self.name_rule.matches(&name) {
                if let Some(hit) = self.hit(&entry, name, None) {
                    self.matched.store(true, atomic::Ordering::Relaxed);
                    hand_in(&found, Ok(hit));
                }
            } else if let Some(similar) = similar.as_mut() {
                if let Some(score) = similar.names.score(&name) {
                    similar.hits.extend(self.hit(&entry, name, Some(score)));
                }
            }
        }
    }

    /// 名字对上了（`similarity`：只是差不多，有多像），别的筛选也都过了的才有。
    fn hit(
        &self,
        entry: &FilesystemEntry,
        name: String,
        similarity: Option<u32>,
    ) -> Option<SearchHit> {
        let search_name = normalize_search_text(&name);
        let metadata = entry.metadata();
        let modified_ms = file_time_ms(metadata.modified().ok());
        let accessed_ms = file_time_ms(metadata.accessed().ok());
        let created_ms = file_time_ms(metadata.created().ok());
        // 回退扫描不读文件内容，类型只按名字猜。
        let mime_type = if entry.kind() == SearchFileKind::File {
            type_for_name_only(&self.types, entry.path())
        } else {
            None
        };
        // 标签只给有标签条件时的候选和最后命中的条目读，名字没对上的不读。
        let filter_tags = self
            .filters
            .needs_tags()
            .then(|| file_core::read_tags(entry.path()).unwrap_or_default());
        let facts = EntryFacts {
            search_name: &search_name,
            kind: entry.kind(),
            mime_type: mime_type.as_deref(),
            size: metadata.len(),
            modified_ms,
            accessed_ms,
            created_ms,
            tags: filter_tags.as_deref().unwrap_or_default(),
        };
        if !self.filters.matches(&facts) {
            return None;
        }
        let tags =
            filter_tags.unwrap_or_else(|| file_core::read_tags(entry.path()).unwrap_or_default());

        Some(SearchHit {
            path: entry.path().to_path_buf(),
            display_name: name,
            kind: entry.kind(),
            size: metadata.len(),
            modified_ms,
            accessed_ms,
            created_ms,
            rank: similarity.map_or(0.0, f64::from),
            snippet: None,
            match_source: match similarity {
                Some(_) => MatchSource::SimilarName,
                None => self.found_by_name,
            },
            tags,
        })
    }

    /// 扫完了：一条真对上的都没有时，名字差不多的，最像的在前。
    fn similar_hits(self) -> Vec<SearchHit> {
        if self.matched.into_inner() {
            return Vec::new();
        }
        let mut hits: Vec<_> = self
            .similar
            .into_iter()
            .flat_map(|own| own.into_inner().expect("恐慌时整个程序就退了").hits)
            .collect();
        hits.sort_by(most_similar_first);
        hits
    }
}

/// 交给收的那一头。它已经不收了（够了、取消了）时 `stop` 也发出去了，下一个条目就会停，这里不用管。
fn hand_in(found: &SyncSender<SearchResult<SearchHit>>, hit: SearchResult<SearchHit>) {
    let _ = found.send(hit);
}

/// 越像越前；一样像的，名字短的（多出来的字少）在前。
fn most_similar_first(left: &SearchHit, right: &SearchHit) -> Ordering {
    right
        .rank
        .total_cmp(&left.rank)
        .then(left.display_name.len().cmp(&right.display_name.len()))
        .then_with(|| left.path.cmp(&right.path))
}

#[cfg(test)]
#[path = "fallback_tests.rs"]
mod tests;
