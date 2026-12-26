use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use notify::EventKind;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use crate::directory_metadata::DiscoveredDirectoryEntry;
use crate::scan::ScanOptions;
use crate::FileError;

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

/// inotify 用不了时轮询目录本身的间隔：
/// 每次只 stat 一个目录，代价很小。
const DIRECTORY_POLL_INTERVAL: Duration = Duration::from_millis(500);

pub struct DirectoryWatcher {
    /// 接收、合并变化的，和用不了 inotify 时隔一会儿看一眼的。不随接收端自动结束，没人看了就停掉。
    tasks: Vec<tokio::task::JoinHandle<()>>,
    events: mpsc::UnboundedReceiver<DirectoryEntryChanges>,
}

mod hub;

impl DirectoryWatcher {
    pub async fn recv(&mut self) -> Option<DirectoryEntryChanges> {
        self.events.recv().await
    }
}

impl Drop for DirectoryWatcher {
    fn drop(&mut self) {
        for task in &self.tasks {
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
    watch_directory_with(path.as_ref(), debounce, hub::subscribe)
}

/// 看着的目录没了以后隔多久看它回来没有：只 stat 一次。
const LOOK_FOR_RETURN: Duration = Duration::from_secs(1);

type RawChangeSender = mpsc::UnboundedSender<Vec<RawEntryChange>>;
type StartNotify = fn(&Path, RawChangeSender) -> notify::Result<hub::Registration>;

/// 对一条路径的 inotify 登记。登记认的是当时那个目录：它删了又建、换成了另一个，听着的就不是这条路径上的了，要重新登记。
struct Listening {
    path: PathBuf,
    start_notify: StartNotify,
    /// 用不了 inotify、改成轮询时没有。
    sender: Option<RawChangeSender>,
    /// 只为持有：丢掉就不再收。
    registration: Option<hub::Registration>,
}

impl Listening {
    /// 重新登记到这条路径现在指着的目录上；还是原来那个时等于没动。先登记好新的再丢旧的，中间来的变化不漏。
    fn renew(&mut self) -> notify::Result<()> {
        if let Some(sender) = &self.sender {
            self.registration = Some((self.start_notify)(&self.path, sender.clone())?);
        }
        Ok(())
    }
}

fn watch_directory_with(
    path: &Path,
    debounce: Duration,
    start_notify: StartNotify,
) -> Result<DirectoryWatcher, FileError> {
    let path = path.to_path_buf();
    let (raw_tx, raw_rx) = mpsc::unbounded_channel();
    let (change_tx, change_rx) = mpsc::unbounded_channel();

    let mut listening = Listening {
        path: path.clone(),
        start_notify,
        sender: Some(raw_tx.clone()),
        registration: None,
    };
    let mut tasks = Vec::new();
    if let Err(notify_error) = listening.renew() {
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
        listening.sender = None;
        tasks.push(tokio::spawn(poll_directory(path.clone(), stamp, raw_tx)));
    }
    tasks.push(tokio::spawn(debounce_events(
        listening, raw_rx, change_tx, debounce,
    )));

    Ok(DirectoryWatcher {
        tasks,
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

#[derive(Debug, Clone, PartialEq)]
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
        // 从一个目录挪到另一个目录：对两边各是一次拿走、一次放进。
        EventKind::Modify(notify::event::ModifyKind::Name(notify::event::RenameMode::Both)) => {
            let listed = |path: &&PathBuf| path.parent() == Some(watched);
            match (paths.first().filter(listed), paths.get(1).filter(listed)) {
                (Some(from), Some(to)) => {
                    vec![RawEntryChange::Renamed(from.clone(), to.clone())]
                }
                (Some(from), None) => vec![RawEntryChange::Removed(from.clone())],
                (None, Some(to)) => vec![RawEntryChange::Added(to.clone())],
                (None, None) => Vec::new(),
            }
        }
        EventKind::Modify(_) => paths
            .first()
            .map(|path| vec![RawEntryChange::ContentChanged(path.clone())])
            .unwrap_or_default(),
    }
}

async fn debounce_events(
    mut listening: Listening,
    mut raw_rx: mpsc::UnboundedReceiver<Vec<RawEntryChange>>,
    change_tx: mpsc::UnboundedSender<DirectoryEntryChanges>,
    debounce: Duration,
) {
    let directory = listening.path.clone();
    let mut listening_here = true;
    loop {
        let arrived = if listening_here {
            raw_rx.recv().await
        } else {
            // 目录没了：听不到它再出现，隔一会儿看一眼。
            match timeout(LOOK_FOR_RETURN, raw_rx.recv()).await {
                Ok(arrived) => arrived,
                Err(_) => Some(vec![RawEntryChange::Rescan]),
            }
        };
        let Some(mut raw) = arrived else {
            return;
        };
        sleep(debounce).await;
        while let Ok(next) = raw_rx.try_recv() {
            raw.extend(next);
        }

        // 一窗变化再多也逐项报：每个变了的路径看一次磁盘，开销只和变了多少有关。整目录重读要把没变的
        // 也全看一遍，往大目录里一直写文件时（复制一批进来）每一窗都重读，越写越慢。只有内核说事件
        // 丢了、监听的目录本身变了、轮询发现变了，才要整个重读。
        let changes = if raw.contains(&RawEntryChange::Rescan) {
            let was_here = listening_here;
            let renewing = tokio::task::spawn_blocking(move || {
                let renewed = listening.renew();
                (listening, renewed)
            });
            let renewed;
            (listening, renewed) = renewing.await.expect("登记监听不会崩");
            listening_here = renewed.is_ok();
            match renewed {
                Ok(()) => {}
                Err(error) if was_here => tracing::warn!(
                    target: "file_core::watch",
                    event = "directory_watch_lost",
                    path = %directory.display(),
                    %error,
                    "watched directory is gone; looking for its return"
                ),
                // 没了的时候说过一次，还没回来就不再说。
                Err(_) => continue,
            }
            vec![ResolvedEntryChange::RescanRequired]
        } else {
            tokio::task::spawn_blocking(move || resolve_touched(touched_paths(raw)))
                .await
                .unwrap_or_default()
        };

        let _ = change_tx.send(DirectoryEntryChanges {
            directory: directory.clone(),
            changes,
        });
    }
}

/// 一个窗口里一个路径的经过。同一个文件在一窗里常有好几件事：复制先建 `.名字.part`、写、改权限、
/// 改时间，再改成正式名（改名又拆成移走、移来、改名三条）；按路径合成一件，每个路径只看一次磁盘。
struct Touched {
    path: PathBuf,
    /// 这一窗里它的第一件事是出现（新建、改名改成它）：窗口开始时它不在，最后也不在就什么都不报。
    appeared_first: bool,
    /// 这一窗里出现过：报新增而不是内容变了（文件夹树据此看要不要重列）。
    arrived: bool,
    /// 改名改成它时的原名；原名是这一窗里才出现的（临时文件改成正式名）就不算改名。
    renamed_from: Option<PathBuf>,
}

/// 按路径合并原始事件，保留每个路径第一次出现的先后。
fn touched_paths(raw: Vec<RawEntryChange>) -> Vec<Touched> {
    let mut touched: Vec<Touched> = Vec::new();
    let mut positions: HashMap<PathBuf, usize> = HashMap::new();
    let mut touch = |path: PathBuf, appearing: bool| -> usize {
        *positions.entry(path.clone()).or_insert_with(|| {
            touched.push(Touched {
                path,
                appeared_first: appearing,
                arrived: false,
                renamed_from: None,
            });
            touched.len() - 1
        })
    };
    let mut arrivals = Vec::new();
    for change in raw {
        match change {
            RawEntryChange::Added(path) => arrivals.push((touch(path, true), None)),
            RawEntryChange::ContentChanged(path) | RawEntryChange::Removed(path) => {
                touch(path, false);
            }
            RawEntryChange::Renamed(from, to) => {
                let from_position = touch(from.clone(), false);
                arrivals.push((touch(to, true), Some((from_position, from))));
            }
            RawEntryChange::Rescan => {}
        }
    }
    for (position, renamed) in arrivals {
        touched[position].arrived = true;
        if let Some((from_position, from)) = renamed {
            if !touched[from_position].appeared_first {
                touched[position].renamed_from = Some(from);
            }
        }
    }
    touched
}

/// 每个路径看一次磁盘（stat，顺带读标签），整窗在线程池里一趟做完。还在的报新增、改名或内容变了，
/// 不在了的报删除；这一窗里才出现又没了的（临时文件）不报。改名的原名又有了同名的新东西时不当改名，
/// 两头各报各的。
fn resolve_touched(touched: Vec<Touched>) -> Vec<ResolvedEntryChange> {
    let found: Vec<Option<DiscoveredDirectoryEntry>> = touched
        .iter()
        .map(|touched| DiscoveredDirectoryEntry::read(&touched.path).ok())
        .collect();
    let present: HashSet<&Path> = touched
        .iter()
        .zip(&found)
        .filter(|(_, entry)| entry.is_some())
        .map(|(touched, _)| touched.path.as_path())
        .collect();
    let renamed_away: HashSet<&Path> = touched
        .iter()
        .zip(&found)
        .filter(|(_, entry)| entry.is_some())
        .filter_map(|(touched, _)| touched.renamed_from.as_deref())
        .filter(|from| !present.contains(from))
        .collect();
    let mut resolved = Vec::with_capacity(touched.len());
    for (touched, entry) in touched.iter().zip(found) {
        match entry {
            Some(entry) => resolved.push(match &touched.renamed_from {
                Some(from) if renamed_away.contains(from.as_path()) => {
                    ResolvedEntryChange::Renamed {
                        from: from.clone(),
                        to: entry,
                    }
                }
                _ if touched.arrived => ResolvedEntryChange::Added(entry),
                _ => ResolvedEntryChange::ContentChanged(entry),
            }),
            None if touched.appeared_first || renamed_away.contains(touched.path.as_path()) => {}
            None => resolved.push(ResolvedEntryChange::Removed {
                path: touched.path.clone(),
            }),
        }
    }
    resolved
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use tracing_subscriber::layer::{Context, SubscriberExt};

    use super::*;

    /// 监视器对一个改过的路径报来的条目。
    fn resolved_entry(path: &Path) -> DiscoveredDirectoryEntry {
        match resolve_touched(touched_paths(vec![RawEntryChange::ContentChanged(
            path.to_path_buf(),
        )]))
        .pop()
        {
            Some(ResolvedEntryChange::ContentChanged(entry)) => entry,
            other => panic!("{}: {other:?}", path.display()),
        }
    }

    /// 模拟 inotify 名额用完。
    fn unavailable_notify(
        _: &Path,
        _: mpsc::UnboundedSender<Vec<RawEntryChange>>,
    ) -> notify::Result<hub::Registration> {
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
        let polling: Vec<_> = watcher
            .tasks
            .iter()
            .map(|task| task.abort_handle())
            .collect();

        drop(watcher);
        tokio::time::sleep(Duration::from_millis(50)).await;

        assert!(polling.iter().all(|task| task.is_finished()));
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
        let hidden_entry = resolved_entry(&hidden);
        let visible_entry = resolved_entry(&visible);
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
        let revealed_entry = resolved_entry(&revealed);
        let other_entry = resolved_entry(&other);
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

        let entry = resolved_entry(&path).display_entry();

        let tags = entry.tags().expect("tags read together with stat");
        assert_eq!(
            tags.iter().map(|tag| tag.name.as_str()).collect::<Vec<_>>(),
            ["work"]
        );
    }

    /// 等到监听器报来 `name` 这个新条目，3 秒内没有就算没收到。
    async fn hears_added(watcher: &mut DirectoryWatcher, name: &str) -> Option<PathBuf> {
        let wait = async {
            while let Some(batch) = watcher.recv().await {
                for change in batch.changes {
                    if let ResolvedEntryChange::Added(entry) = change {
                        if entry.path().file_name() == Some(name.as_ref()) {
                            return Some(entry.path().to_path_buf());
                        }
                    }
                }
            }
            None
        };
        tokio::time::timeout(Duration::from_secs(3), wait)
            .await
            .ok()
            .flatten()
    }

    /// 同一个文件夹用真实路径和符号链接各开一份：两边都刷新，各按自己打开的路径报（B-032）。
    #[tokio::test]
    async fn a_folder_opened_through_two_paths_refreshes_both() {
        let base = tempfile::tempdir().unwrap();
        let real = base.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut through_real = watch_directory(&real, Duration::from_millis(20)).unwrap();
        let mut through_link = watch_directory(&link, Duration::from_millis(20)).unwrap();

        std::fs::write(real.join("one"), b"1").unwrap();

        assert_eq!(
            hears_added(&mut through_real, "one").await,
            Some(real.join("one"))
        );
        assert_eq!(
            hears_added(&mut through_link, "one").await,
            Some(link.join("one"))
        );
    }

    /// 关掉经符号链接开的那份，经真实路径开的那份照样刷新（B-032）。
    #[tokio::test]
    async fn closing_one_path_of_a_folder_keeps_the_other_refreshing() {
        let base = tempfile::tempdir().unwrap();
        let real = base.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut through_real = watch_directory(&real, Duration::from_millis(20)).unwrap();
        drop(watch_directory(&link, Duration::from_millis(20)).unwrap());

        std::fs::write(real.join("two"), b"2").unwrap();

        assert_eq!(
            hears_added(&mut through_real, "two").await,
            Some(real.join("two"))
        );
    }

    /// 文件夹删了又建回来，旧的那份还开着时再打开它：新打开的这份能刷新（B-032）。
    #[tokio::test]
    async fn a_recreated_folder_refreshes_while_its_old_listing_is_still_open() {
        let base = tempfile::tempdir().unwrap();
        let directory = base.path().join("out");
        std::fs::create_dir(&directory).unwrap();
        let _old = watch_directory(&directory, Duration::from_millis(20)).unwrap();
        std::fs::remove_dir(&directory).unwrap();
        std::fs::create_dir(&directory).unwrap();
        // 旧的那份要先听到目录删了；用户删完再打开，中间总有这么一会儿。
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut reopened = watch_directory(&directory, Duration::from_millis(20)).unwrap();

        std::fs::write(directory.join("three"), b"3").unwrap();

        assert_eq!(
            hears_added(&mut reopened, "three").await,
            Some(directory.join("three"))
        );
    }
}
