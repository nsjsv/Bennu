use std::path::{Path, PathBuf};
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use tokio::time::sleep;

use crate::directory_metadata::DiscoveredDirectoryEntry;
use crate::scan::{is_hidden_name, ScanOptions};
use crate::FileError;

/// 单窗口聚合后允许的最大条目变更数：超过就整目录重读（RescanRequired）。界面把一批变化合进列表时
/// 每个新条目二分一次找位置，1024 个在 10 万项的目录里约 1 ms；再多（每秒几千个文件涌进来）重读
/// 一次比逐个二分省。原来是 64：那时每批都整表重排，往大目录里复制一批文件就一直在重读。
const ENTRY_CHANGE_RESCAN_THRESHOLD: usize = 1024;

/// watcher 产出的一条条目级变更。新增/改名目标/内容变化的条目都在
/// resolve 阶段完成 stat（携带完整显示元数据），应用方无需再做 IO。
#[derive(Debug, Clone)]
pub enum ResolvedEntryChange {
    Added(DiscoveredDirectoryEntry),
    Removed {
        path: PathBuf,
    },
    Renamed {
        from: PathBuf,
        to: DiscoveredDirectoryEntry,
    },
    ContentChanged(DiscoveredDirectoryEntry),
    RescanRequired,
}

impl ResolvedEntryChange {
    /// 这条变化会不会改动按 `options` 列出的列表。看不见的变化（不显示隐藏文件时
    /// 隐藏条目的增删改）不必叫醒界面，更不能让它重扫。
    pub fn affects_listing(&self, options: &ScanOptions) -> bool {
        match self {
            Self::Added(entry) | Self::ContentChanged(entry) => options.includes_path(entry.path()),
            Self::Removed { path } => options.includes_path(path),
            Self::Renamed { from, to } => {
                options.includes_path(from) || options.includes_path(to.path())
            }
            Self::RescanRequired => true,
        }
    }
}

/// 一个受监视目录在一个防抖窗口内的聚合变更。
#[derive(Debug, Clone)]
pub struct DirectoryEntryChanges {
    pub directory: PathBuf,
    pub changes: Vec<ResolvedEntryChange>,
}

/// inotify 用不了时轮询目录本身的间隔，取 KDE `KDirWatch` 本地目录的默认值：
/// 每次只 stat 一个目录，代价很小。
const DIRECTORY_POLL_INTERVAL: Duration = Duration::from_millis(500);

pub struct DirectoryWatcher {
    source: WatchSource,
    events: mpsc::UnboundedReceiver<DirectoryEntryChanges>,
}

/// 变化从哪来：inotify，或者它建不起来时的目录轮询（同 KDirWatch 退回 stat）。
enum WatchSource {
    /// 只为持有：丢掉就停止监听。
    Notify {
        _watcher: RecommendedWatcher,
    },
    Polling(tokio::task::JoinHandle<()>),
}

impl DirectoryWatcher {
    pub async fn recv(&mut self) -> Option<DirectoryEntryChanges> {
        self.events.recv().await
    }
}

impl Drop for DirectoryWatcher {
    fn drop(&mut self) {
        // 轮询任务不随接收端自动结束，没人看了就停掉。
        if let WatchSource::Polling(task) = &self.source {
            task.abort();
        }
    }
}

/// 监听一个目录的条目变化。inotify 建不起来（如名额用完）时退回轮询目录本身，
/// 只能发现条目增删改名（发现不了已有文件内容变化），与 KDirWatch 的 stat 方式相同；
/// 只有目录连 stat 都做不到时才失败。
pub fn watch_directory(
    path: impl AsRef<Path>,
    debounce: Duration,
) -> Result<DirectoryWatcher, FileError> {
    watch_directory_with(path.as_ref(), debounce, start_notify_watcher)
}

fn start_notify_watcher(
    path: &Path,
    raw_tx: mpsc::UnboundedSender<Vec<RawEntryChange>>,
) -> notify::Result<RecommendedWatcher> {
    let watched = path.to_path_buf();
    let mut watcher =
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| match result {
            Ok(event) => {
                let _ = raw_tx.send(raw_entry_changes(&watched, &event));
            }
            Err(_) => {
                let _ = raw_tx.send(vec![RawEntryChange::Rescan]);
            }
        })?;
    watcher.watch(path, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

fn watch_directory_with(
    path: &Path,
    debounce: Duration,
    start_notify: impl FnOnce(
        &Path,
        mpsc::UnboundedSender<Vec<RawEntryChange>>,
    ) -> notify::Result<RecommendedWatcher>,
) -> Result<DirectoryWatcher, FileError> {
    let path = path.to_path_buf();
    let (raw_tx, raw_rx) = mpsc::unbounded_channel();
    let (change_tx, change_rx) = mpsc::unbounded_channel();

    let source = match start_notify(&path, raw_tx.clone()) {
        Ok(watcher) => WatchSource::Notify { _watcher: watcher },
        Err(notify_error) => {
            let stamp = std::fs::symlink_metadata(&path)
                .map(|metadata| directory_stamp(&metadata))
                .map_err(|source| FileError::Watch {
                    path: path.clone(),
                    message: format!("{notify_error}; polling also failed: {source}"),
                })?;
            tracing::warn!(
                target: "file_core::watch",
                event = "directory_watch_polling",
                path = %path.display(),
                error = %notify_error,
                "directory cannot be watched; polling it for changes"
            );
            WatchSource::Polling(tokio::spawn(poll_directory(path.clone(), stamp, raw_tx)))
        }
    };

    tokio::spawn(debounce_events(path, raw_rx, change_tx, debounce));

    Ok(DirectoryWatcher {
        source,
        events: change_rx,
    })
}

/// 目录本身的身份与时间：条目增删改名会改 mtime/ctime，目录被换会改 dev/ino。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DirectoryStamp {
    #[cfg(unix)]
    identity: (u64, u64),
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    changed: (i64, i64),
}

fn directory_stamp(metadata: &std::fs::Metadata) -> DirectoryStamp {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        DirectoryStamp {
            identity: (metadata.dev(), metadata.ino()),
            modified: metadata.modified().ok(),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
    #[cfg(not(unix))]
    {
        DirectoryStamp {
            modified: metadata.modified().ok(),
        }
    }
}

/// 目录本身变了就要求整目录重读；读不到（被删、被换、没权限）也算变了，由重读给出真实结果。
async fn poll_directory(
    path: PathBuf,
    stamp: DirectoryStamp,
    raw_tx: mpsc::UnboundedSender<Vec<RawEntryChange>>,
) {
    let mut last = Some(stamp);
    loop {
        sleep(DIRECTORY_POLL_INTERVAL).await;
        let current = tokio::fs::symlink_metadata(&path)
            .await
            .ok()
            .map(|metadata| directory_stamp(&metadata));
        if current != last {
            last = current;
            if raw_tx.send(vec![RawEntryChange::Rescan]).is_err() {
                return;
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum RawEntryChange {
    Added(PathBuf),
    Removed(PathBuf),
    Renamed(PathBuf, PathBuf),
    ContentChanged(PathBuf),
    Rescan,
}

fn raw_entry_changes(watched: &Path, event: &notify::Event) -> Vec<RawEntryChange> {
    if event.need_rescan() {
        return vec![RawEntryChange::Rescan];
    }
    let paths = &event.paths;
    match &event.kind {
        // 不是改动（溢出已按 need_rescan 处理）。读目录本身也报访问，所以访问不能引出重读，
        // 否则重读又引出访问，没完没了。
        EventKind::Other | EventKind::Access(_) | EventKind::Any => Vec::new(),
        // 说的是监听的路径自己（属性改了、被删被换；当目录浏览的压缩包文件被改写）：它不是
        // 自己列表里的一项，当成条目会让它出现在自己里面。和轮询一样整个重读，由重读给出真实结果。
        _ if paths.iter().any(|path| path == watched) => vec![RawEntryChange::Rescan],
        EventKind::Create(_) => paths
            .first()
            .map(|path| vec![RawEntryChange::Added(path.clone())])
            .unwrap_or_default(),
        EventKind::Remove(_) => paths
            .first()
            .map(|path| vec![RawEntryChange::Removed(path.clone())])
            .unwrap_or_default(),
        EventKind::Modify(notify::event::ModifyKind::Name(notify::event::RenameMode::From)) => {
            paths
                .first()
                .map(|path| vec![RawEntryChange::Removed(path.clone())])
                .unwrap_or_default()
        }
        EventKind::Modify(notify::event::ModifyKind::Name(notify::event::RenameMode::To)) => paths
            .first()
            .map(|path| vec![RawEntryChange::Added(path.clone())])
            .unwrap_or_default(),
        EventKind::Modify(notify::event::ModifyKind::Name(notify::event::RenameMode::Both)) => {
            match (paths.first(), paths.get(1)) {
                (Some(from), Some(to)) => {
                    vec![RawEntryChange::Renamed(from.clone(), to.clone())]
                }
                _ => Vec::new(),
            }
        }
        EventKind::Modify(_) => paths
            .first()
            .map(|path| vec![RawEntryChange::ContentChanged(path.clone())])
            .unwrap_or_default(),
    }
}

async fn debounce_events(
    path: PathBuf,
    mut raw_rx: mpsc::UnboundedReceiver<Vec<RawEntryChange>>,
    change_tx: mpsc::UnboundedSender<DirectoryEntryChanges>,
    debounce: Duration,
) {
    while let Some(first_batch) = raw_rx.recv().await {
        let mut raw = first_batch;
        sleep(debounce).await;
        while let Ok(next) = raw_rx.try_recv() {
            raw.extend(next);
        }

        let folded = fold_raw_changes(raw);
        let changes = if folded.len() > ENTRY_CHANGE_RESCAN_THRESHOLD
            || folded.contains(&RawEntryChange::Rescan)
        {
            vec![ResolvedEntryChange::RescanRequired]
        } else {
            resolve_raw_changes(folded).await
        };

        let _ = change_tx.send(DirectoryEntryChanges {
            directory: path.clone(),
            changes,
        });
    }
}

// 仅折叠确定性的模式（创建后立刻删除）；其余依赖应用方的幂等
// （重复删除/内容更新找不到条目时为 no-op），避免有状态折叠引入顺序 bug。
fn fold_raw_changes(raw: Vec<RawEntryChange>) -> Vec<RawEntryChange> {
    let mut folded: Vec<RawEntryChange> = Vec::with_capacity(raw.len());
    for change in raw {
        let cancels_pending_add = matches!(&change, RawEntryChange::Removed(path)
            if matches!(folded.last(), Some(RawEntryChange::Added(added)) if added == path));
        if cancels_pending_add {
            folded.pop();
            continue;
        }
        folded.push(change);
    }
    folded
}

async fn resolve_raw_changes(folded: Vec<RawEntryChange>) -> Vec<ResolvedEntryChange> {
    let mut resolved = Vec::with_capacity(folded.len());
    for change in folded {
        match change {
            RawEntryChange::Rescan => resolved.push(ResolvedEntryChange::RescanRequired),
            RawEntryChange::Added(path) => {
                if let Some(entry) = discovered_entry_at(&path).await {
                    resolved.push(ResolvedEntryChange::Added(entry));
                }
                // stat 失败说明条目已消失；后续 Removed/RescanRequired 会纠正。
            }
            RawEntryChange::Removed(path) => resolved.push(ResolvedEntryChange::Removed { path }),
            RawEntryChange::Renamed(from, to) => match discovered_entry_at(&to).await {
                Some(entry) => resolved.push(ResolvedEntryChange::Renamed { from, to: entry }),
                // 目标已不可见（改名后又被删）：按源删除处理，语义等价。
                None => resolved.push(ResolvedEntryChange::Removed { path: from }),
            },
            RawEntryChange::ContentChanged(path) => {
                if let Some(entry) = discovered_entry_at(&path).await {
                    resolved.push(ResolvedEntryChange::ContentChanged(entry));
                }
            }
        }
    }
    resolved
}

async fn discovered_entry_at(path: &Path) -> Option<DiscoveredDirectoryEntry> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let entry = observed_entry_at(&path)?;
        entry.read_attributes();
        Some(entry)
    })
    .await
    .ok()
    .flatten()
}

fn observed_entry_at(path: &Path) -> Option<DiscoveredDirectoryEntry> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    let name = path.file_name()?.to_os_string();
    let is_hidden = is_hidden_name(&name);
    let file_type = metadata.file_type();
    let kind = if file_type.is_dir() {
        crate::entry::FileKind::Directory
    } else if file_type.is_file() {
        crate::entry::FileKind::File
    } else if file_type.is_symlink() {
        crate::entry::FileKind::Symlink
    } else {
        crate::entry::FileKind::Other
    };
    Some(DiscoveredDirectoryEntry::with_complete_filesystem_metadata(
        path.to_path_buf(),
        name,
        kind,
        is_hidden,
        file_type.is_symlink(),
        &metadata,
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use tracing_subscriber::layer::{Context, SubscriberExt};

    use super::*;

    /// 模拟 inotify 名额用完。
    fn unavailable_notify(
        _: &Path,
        _: mpsc::UnboundedSender<Vec<RawEntryChange>>,
    ) -> notify::Result<RecommendedWatcher> {
        Err(notify::Error::generic("inotify watch limit reached"))
    }

    struct PollingWarningCounter(Arc<AtomicUsize>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for PollingWarningCounter {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            struct EventName(bool);
            impl tracing::field::Visit for EventName {
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    if field.name() == "event" && value == "directory_watch_polling" {
                        self.0 = true;
                    }
                }
                fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
            }
            let mut name = EventName(false);
            event.record(&mut name);
            if name.0 {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    #[tokio::test]
    async fn a_folder_that_cannot_be_watched_is_polled_for_new_entries() {
        let directory = tempfile::tempdir().unwrap();
        let warnings = Arc::new(AtomicUsize::new(0));
        let subscriber =
            tracing_subscriber::registry().with(PollingWarningCounter(Arc::clone(&warnings)));
        let mut watcher = tracing::subscriber::with_default(subscriber, || {
            watch_directory_with(
                directory.path(),
                Duration::from_millis(20),
                unavailable_notify,
            )
        })
        .unwrap();
        assert_eq!(warnings.load(Ordering::SeqCst), 1);

        std::fs::write(directory.path().join("new.txt"), b"new").unwrap();

        let changes = tokio::time::timeout(Duration::from_secs(5), watcher.recv())
            .await
            .expect("polling should notice the new entry")
            .unwrap();
        assert_eq!(changes.directory, directory.path());
        assert!(matches!(
            changes.changes.as_slice(),
            [ResolvedEntryChange::RescanRequired]
        ));
    }

    #[tokio::test]
    async fn dropping_a_polling_watcher_stops_polling() {
        let directory = tempfile::tempdir().unwrap();
        let watcher = watch_directory_with(
            directory.path(),
            Duration::from_millis(20),
            unavailable_notify,
        )
        .unwrap();
        let WatchSource::Polling(task) = &watcher.source else {
            panic!("the watcher should have fallen back to polling");
        };
        let poll = task.abort_handle();

        drop(watcher);
        tokio::time::sleep(Duration::from_millis(50)).await;

        assert!(poll.is_finished());
    }

    #[test]
    fn a_folder_that_cannot_even_be_read_fails_to_watch() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing");

        let outcome = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                watch_directory_with(&missing, Duration::from_millis(20), unavailable_notify)
                    .map(|_| ())
            });

        assert!(matches!(outcome, Err(FileError::Watch { path, .. }) if path == missing));
    }

    /// 看不见的变化在监视源头就丢掉；看得见的一端（改名的任一端）要留着。
    #[tokio::test]
    async fn only_changes_to_listed_entries_affect_the_listing() {
        let directory = tempfile::tempdir().unwrap();
        let hidden = directory.path().join(".log");
        let visible = directory.path().join("notes.txt");
        std::fs::write(&hidden, b"h").unwrap();
        std::fs::write(&visible, b"v").unwrap();
        let hidden_entry = discovered_entry_at(&hidden).await.unwrap();
        let visible_entry = discovered_entry_at(&visible).await.unwrap();
        let excluded = ScanOptions::default();
        let included = ScanOptions {
            include_hidden: true,
            ..ScanOptions::default()
        };

        let hidden_changes = [
            ResolvedEntryChange::ContentChanged(hidden_entry.clone()),
            ResolvedEntryChange::Added(hidden_entry.clone()),
            ResolvedEntryChange::Removed {
                path: hidden.clone(),
            },
        ];
        for change in &hidden_changes {
            assert!(!change.affects_listing(&excluded));
            assert!(change.affects_listing(&included));
        }
        let hiding = ResolvedEntryChange::Renamed {
            from: visible.clone(),
            to: hidden_entry,
        };
        let revealing = ResolvedEntryChange::Renamed {
            from: hidden,
            to: visible_entry,
        };
        assert!(hiding.affects_listing(&excluded));
        assert!(revealing.affects_listing(&excluded));
        assert!(ResolvedEntryChange::RescanRequired.affects_listing(&excluded));
    }

    /// 点名路径途经的隐藏条目在列表里，它的变化要放行；同目录别的隐藏条目照旧丢掉。
    #[tokio::test]
    async fn changes_to_the_revealed_hidden_entry_affect_the_listing() {
        let directory = tempfile::tempdir().unwrap();
        let revealed = directory.path().join(".config");
        let other = directory.path().join(".cache");
        std::fs::create_dir(&revealed).unwrap();
        std::fs::create_dir(&other).unwrap();
        let revealed_entry = discovered_entry_at(&revealed).await.unwrap();
        let other_entry = discovered_entry_at(&other).await.unwrap();
        let options = ScanOptions {
            revealed_path: Some(revealed.join("fish")),
            ..ScanOptions::default()
        };

        assert!(ResolvedEntryChange::Added(revealed_entry).affects_listing(&options));
        assert!(ResolvedEntryChange::Removed {
            path: revealed.clone()
        }
        .affects_listing(&options));
        assert!(!ResolvedEntryChange::Added(other_entry).affects_listing(&options));
        assert!(!ResolvedEntryChange::Removed { path: other }.affects_listing(&options));
    }

    /// 监听的路径自己变了（给打开着的文件夹、当目录浏览的压缩包加标签）：要求整个重读，
    /// 不能当成它自己列表里的一项——那样它会出现在自己里面，界面沿展开树走时没完没了。
    #[tokio::test]
    async fn a_change_to_the_watched_path_itself_asks_for_a_rescan() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("open-folder");
        std::fs::create_dir(&folder).unwrap();
        let archive = directory.path().join("browsed.zip");
        std::fs::write(&archive, b"zip").unwrap();

        for watched in [&folder, &archive] {
            let mut watcher = watch_directory(watched, Duration::from_millis(20)).unwrap();
            xattr::set(watched, crate::tags::TAGS_ATTRIBUTE, b"work").unwrap();

            let changes = tokio::time::timeout(Duration::from_secs(5), watcher.recv())
                .await
                .expect("the change is reported")
                .unwrap();
            assert_eq!(&changes.directory, watched);
            assert!(
                matches!(
                    changes.changes.as_slice(),
                    [ResolvedEntryChange::RescanRequired]
                ),
                "{}: {:?}",
                watched.display(),
                changes.changes
            );
        }
    }

    /// 读目录会报一次对它自己的访问：不能因此重读，否则重读又引出访问，一直转下去。
    #[tokio::test]
    async fn reading_the_watched_folder_reports_nothing() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("a.txt"), b"a").unwrap();
        let mut watcher = watch_directory(directory.path(), Duration::from_millis(20)).unwrap();

        let listed = std::fs::read_dir(directory.path()).unwrap().count();

        assert_eq!(listed, 1);
        assert!(
            tokio::time::timeout(Duration::from_millis(300), watcher.recv())
                .await
                .is_err()
        );
    }

    /// 带标签的文件被改了：换上的新条目一进列表就带着标签，不用等界面再读一次。
    #[tokio::test]
    async fn changed_entries_arrive_with_their_tags_already_read() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tagged.txt");
        std::fs::write(&path, b"x").unwrap();
        xattr::set(&path, crate::tags::TAGS_ATTRIBUTE, b"work").unwrap();

        let entry = discovered_entry_at(&path).await.unwrap().display_entry();

        let tags = entry.tags().expect("tags read together with stat");
        assert_eq!(
            tags.iter().map(|tag| tag.name.as_str()).collect::<Vec<_>>(),
            ["work"]
        );
    }
}
