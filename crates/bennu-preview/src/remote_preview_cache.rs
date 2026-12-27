use std::ffi::OsString;
use std::io;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use file_core::{copy_path_with_options, CopiedTarget, FileTransferOptions, ProgressSender};
use tokio::fs;
use tokio_util::sync::CancellationToken;

const NETWORK_PREVIEW_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
/// 磁盘侧容量预算：缓存总量不允许越过该值，防止长期使用无限膨胀。
const NETWORK_PREVIEW_CACHE_MAX_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct RemotePreviewCacheRequest {
    pub source_path: PathBuf,
    pub cache_dir: PathBuf,
    pub cancel: CancellationToken,
}

impl RemotePreviewCacheRequest {
    pub(crate) fn new(source_path: PathBuf, cache_dir: PathBuf, cancel: CancellationToken) -> Self {
        Self {
            source_path,
            cache_dir,
            cancel,
        }
    }
}

pub(crate) fn default_remote_preview_cache_dir() -> PathBuf {
    file_core::app_dirs::app_cache_dir().join("network-preview")
}

pub(crate) async fn cache_remote_preview_file(
    request: RemotePreviewCacheRequest,
    progress: ProgressSender,
) -> Result<PathBuf, String> {
    fs::create_dir_all(&request.cache_dir)
        .await
        .map_err(|error| {
            format!(
                "could not create remote preview cache {:?}: {error}",
                request.cache_dir
            )
        })?;

    let now = SystemTime::now();
    log_cache_cleanup_failure(
        &request.cache_dir,
        "remove expired files",
        remove_expired_remote_preview_files(&request.cache_dir, now).await,
    );
    // 每次缓存流程先做容量预算清理，覆盖会话首次预览与长期未预览后的再次进入。
    log_cache_cleanup_failure(
        &request.cache_dir,
        "enforce size budget",
        enforce_remote_preview_cache_budget_with_limit(
            &request.cache_dir,
            NETWORK_PREVIEW_CACHE_MAX_BYTES,
        )
        .await,
    );

    let source_metadata = fs::metadata(&request.source_path).await.map_err(|error| {
        format!(
            "could not read remote preview source {:?}: {error}",
            request.source_path
        )
    })?;
    if !source_metadata.is_file() {
        return Err(format!(
            "remote preview source is not a regular file: {:?}",
            request.source_path
        ));
    }

    let cache_path =
        remote_preview_cache_path(&request.cache_dir, &request.source_path, &source_metadata);
    if cached_file_is_fresh(&cache_path, now).await {
        return Ok(cache_path);
    }

    // 先下载进缓存目录里这一次自己的临时目录，下完再挪到位。复制在失败、取消时会留下没写完的
    // `.part`（用户的复制要留，这里是缓存的内部文件），所以临时目录由缓存自己整个删掉——
    // 预览常被切走取消，不删的话缓存里会堆满半截文件。每次一个新的：切走又马上回来时，上一次的还在停，
    // 它删的只能是它自己的。没删掉的（程序被杀）半小时后按过期清掉。
    let incoming = tempfile::Builder::new()
        .prefix(".incoming-")
        .tempdir_in(&request.cache_dir)
        .map_err(|error| format!("could not prepare remote preview download: {error}"))?;
    let downloaded = incoming.path().join("file");
    let transfer_options =
        FileTransferOptions::running(request.cancel).with_progress_sender(progress);
    // 预览缓存只需要文件内容:权限/扩展属性/ACL 与缓存语义无关,所以不采用
    // metadata_loss;修改时间没能恢复仍然作为错误返回。
    let moved_into_place =
        match copy_path_with_options(&request.source_path, &downloaded, transfer_options).await {
            Ok(CopiedTarget { .. }) => store_downloaded(&downloaded, &cache_path).await,
            Err(stopped) => Err(format!(
                "could not download remote preview file: {}",
                stopped.error
            )),
        };
    drop(incoming);
    moved_into_place?;
    // 下载新增文件后再次清理，保证总量始终在预算内。
    log_cache_cleanup_failure(
        &request.cache_dir,
        "enforce size budget",
        enforce_remote_preview_cache_budget_with_limit(
            &request.cache_dir,
            NETWORK_PREVIEW_CACHE_MAX_BYTES,
        )
        .await,
    );
    Ok(cache_path)
}

/// 下好的文件挪到位，先把它的修改时间记成下载完的这一刻：缓存项多旧（30 分钟过期、超预算先删最旧的）
/// 都按缓存文件的修改时间算，复制却保留了源文件的。按源文件的算，改过超过 30 分钟的文件刚下完就算
/// 过期，每次预览都重新下载（2026-12-07）。挪到位之前改，免得别的清理在中间把它当过期删掉。源文件
/// 换了版本靠缓存键里的大小和修改时间认，不靠这个。
async fn store_downloaded(downloaded: &Path, cache_path: &Path) -> Result<(), String> {
    let file = fs::File::open(downloaded)
        .await
        .map_err(|error| format!("could not open downloaded preview file: {error}"))?;
    // 只改时间，只读打开就行（复制保留了源文件的权限，可能是只读的）。
    file.into_std()
        .await
        .set_modified(SystemTime::now())
        .map_err(|error| format!("could not date downloaded preview file: {error}"))?;
    fs::rename(downloaded, cache_path)
        .await
        .map_err(|error| format!("could not store remote preview file: {error}"))
}

/// 清理只为控制缓存占用，失败不影响这次预览；但要留下记录，否则缓存会悄悄越积越多。
fn log_cache_cleanup_failure(cache_dir: &Path, step: &'static str, outcome: io::Result<()>) {
    if let Err(error) = outcome {
        tracing::warn!(
            event = "remote_preview_cache_cleanup_failed",
            step,
            cache_dir = %cache_dir.display(),
            %error,
            "remote preview cache cleanup failed"
        );
    }
}

fn remote_preview_cache_path(
    cache_dir: &Path,
    source_path: &Path,
    source_metadata: &std::fs::Metadata,
) -> PathBuf {
    let signature = remote_preview_cache_signature(source_path, source_metadata);
    let mut file_name = OsString::from(format!("network-preview-{signature}"));
    if let Some(extension) = source_path.extension() {
        file_name.push(".");
        file_name.push(extension);
    }
    cache_dir.join(file_name)
}

fn remote_preview_cache_signature(
    source_path: &Path,
    source_metadata: &std::fs::Metadata,
) -> String {
    let mut hasher = blake3::Hasher::new();
    update_signature_field(&mut hasher, b"bennu-network-preview");
    #[cfg(unix)]
    {
        update_signature_field(&mut hasher, source_path.as_os_str().as_bytes());
    }
    #[cfg(not(unix))]
    {
        let path_text = source_path.to_string_lossy();
        update_signature_field(&mut hasher, path_text.as_bytes());
    }
    update_signature_field(&mut hasher, &source_metadata.len().to_le_bytes());
    update_signature_field(
        &mut hasher,
        &modified_signature(source_metadata).to_le_bytes(),
    );
    hasher.finalize().to_hex().to_string()
}

fn modified_signature(metadata: &std::fs::Metadata) -> u128 {
    metadata
        .modified()
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

fn update_signature_field(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

async fn cached_file_is_fresh(path: &Path, now: SystemTime) -> bool {
    let Ok(metadata) = fs::metadata(path).await else {
        return false;
    };
    metadata.is_file()
        && metadata
            .modified()
            .is_ok_and(|modified| !cache_entry_is_expired(modified, now))
}

async fn remove_expired_remote_preview_files(cache_dir: &Path, now: SystemTime) -> io::Result<()> {
    let mut entries = match fs::read_dir(cache_dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };

    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let Some(metadata) = entry_metadata_unless_gone(&entry).await? else {
            continue;
        };
        let expired = metadata
            .modified()
            .map(|modified| cache_entry_is_expired(modified, now))
            .unwrap_or(true);
        if !expired {
            continue;
        }

        let outcome = if metadata.is_dir() {
            fs::remove_dir_all(&path).await
        } else {
            fs::remove_file(&path).await
        };
        if let Err(error) = outcome {
            if error.kind() != io::ErrorKind::NotFound {
                return Err(error);
            }
        }
    }

    Ok(())
}

fn cache_entry_is_expired(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .map(|age| age > NETWORK_PREVIEW_CACHE_TTL)
        .unwrap_or(false)
}

async fn enforce_remote_preview_cache_budget_with_limit(
    cache_dir: &Path,
    max_total_bytes: u64,
) -> io::Result<()> {
    let mut entries = match fs::read_dir(cache_dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        let Some(metadata) = entry_metadata_unless_gone(&entry).await? else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        files.push((
            entry.path(),
            metadata.len(),
            metadata.modified().unwrap_or(UNIX_EPOCH),
        ));
    }

    let mut total_bytes: u64 = files.iter().map(|(_, size, _)| size).sum();
    if total_bytes <= max_total_bytes {
        return Ok(());
    }
    // 超预算按 modified 最旧优先删除：缓存项的 modified 是下载完的时刻（`store_downloaded`），刚下载的
    // 最新，必被保留。
    // 某个删不掉就接着删下一个，尽量回到预算内，最后报第一个失败。
    files.sort_by_key(|(_, _, modified)| *modified);
    let mut first_failure = None;
    for (path, size, _) in files {
        if total_bytes <= max_total_bytes {
            break;
        }
        match fs::remove_file(&path).await {
            Ok(()) => total_bytes = total_bytes.saturating_sub(size),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                total_bytes = total_bytes.saturating_sub(size);
            }
            Err(error) => {
                first_failure.get_or_insert(error);
            }
        }
    }
    first_failure.map_or(Ok(()), Err)
}

/// 条目在列目录和取元数据之间被别处删掉不算失败；其余读不到的情况如实返回。
async fn entry_metadata_unless_gone(entry: &fs::DirEntry) -> io::Result<Option<std::fs::Metadata>> {
    match entry.metadata().await {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tempfile::tempdir;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::*;

    #[tokio::test]
    async fn cache_remote_preview_file_reuses_fresh_cached_file() {
        let temp_dir = tempdir().expect("temp dir");
        let source = temp_dir.path().join("remote.txt");
        let cache_dir = temp_dir.path().join("cache");
        tokio::fs::write(&source, b"remote")
            .await
            .expect("write source");

        let cached = cache_once(&source, &cache_dir).await;
        tokio::fs::write(&cached, b"cached")
            .await
            .expect("mark cache");

        let reused = cache_once(&source, &cache_dir).await;

        assert_eq!(reused, cached);
        assert_eq!(
            tokio::fs::read(reused).await.expect("read reused cache"),
            b"cached"
        );
    }

    #[tokio::test]
    async fn cache_remote_preview_file_uses_new_path_when_source_size_changes() {
        let temp_dir = tempdir().expect("temp dir");
        let source = temp_dir.path().join("remote.txt");
        let cache_dir = temp_dir.path().join("cache");
        tokio::fs::write(&source, b"one")
            .await
            .expect("write source");
        let first = cache_once(&source, &cache_dir).await;

        tokio::fs::write(&source, b"one plus more")
            .await
            .expect("rewrite source");
        let second = cache_once(&source, &cache_dir).await;

        assert_ne!(first, second);
        assert_eq!(
            tokio::fs::read(second).await.expect("read changed cache"),
            b"one plus more"
        );
    }

    #[tokio::test]
    async fn remove_expired_remote_preview_files_clears_old_entries() {
        let temp_dir = tempdir().expect("temp dir");
        let cache_dir = temp_dir.path().join("cache");
        tokio::fs::create_dir(&cache_dir)
            .await
            .expect("create cache");
        let entry = cache_dir.join("network-preview-old.txt");
        tokio::fs::write(&entry, b"old").await.expect("write old");

        let future_now = SystemTime::now() + Duration::from_secs(60 * 60);
        remove_expired_remote_preview_files(&cache_dir, future_now)
            .await
            .expect("cleanup");

        assert!(!entry.exists());
    }

    /// 下载被取消：缓存目录里什么半截东西都不留（复制本身会把没写完的留成 `.part`）。
    #[tokio::test]
    async fn a_canceled_download_leaves_nothing_in_the_cache() {
        let temp_dir = tempdir().expect("temp dir");
        let source = temp_dir.path().join("remote.bin");
        let cache_dir = temp_dir.path().join("cache");
        tokio::fs::write(&source, vec![1; 1 << 20])
            .await
            .expect("write source");
        let cancel = CancellationToken::new();
        cancel.cancel();
        let (progress, _receiver) = mpsc::unbounded_channel();
        let request = RemotePreviewCacheRequest::new(source.clone(), cache_dir.clone(), cancel);

        assert!(cache_remote_preview_file(request, progress).await.is_err());

        let mut left = tokio::fs::read_dir(&cache_dir).await.expect("cache dir");
        assert!(left.next_entry().await.expect("read cache dir").is_none());
    }

    /// 切走又马上回来、两个窗口看同一个文件：几次下载叠在一起，取消了的那次收拾自己的，不碰还在下的。
    #[tokio::test(flavor = "multi_thread")]
    async fn overlapping_downloads_of_one_file_do_not_remove_each_other() {
        let temp_dir = tempdir().expect("temp dir");
        let source = temp_dir.path().join("remote.bin");
        std::fs::write(&source, vec![7; 4 << 20]).expect("write source");
        for round in 0..10 {
            let cache_dir = temp_dir.path().join(format!("cache-{round}"));
            let downloads = (0..8).map(|index| {
                let cancel = CancellationToken::new();
                let canceled = index % 2 == 1;
                if canceled {
                    cancel.cancel();
                }
                let (progress, _receiver) = mpsc::unbounded_channel();
                let request =
                    RemotePreviewCacheRequest::new(source.clone(), cache_dir.clone(), cancel);
                let download = tokio::spawn(cache_remote_preview_file(request, progress));
                async move { (canceled, download.await.expect("download task")) }
            });
            for (canceled, outcome) in futures::future::join_all(downloads).await {
                match canceled {
                    // 别人已经下好了的话，取消了的那次也拿得到。
                    true => drop(outcome),
                    false => {
                        let cached = std::fs::read(outcome.expect("download")).expect("cached");
                        assert_eq!(cached.len(), 4 << 20);
                    }
                }
            }
            let left = std::fs::read_dir(&cache_dir).expect("cache dir").count();
            assert_eq!(left, 1, "only the finished download stays");
        }
    }

    /// 源文件很久以前改过：刚下好的缓存项照样从下载完算年龄，第二次预览直接用它，不重新下载。
    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_changed_long_ago_is_downloaded_once() {
        use std::os::unix::fs::MetadataExt;

        let temp_dir = tempdir().expect("temp dir");
        let source = temp_dir.path().join("old.txt");
        let cache_dir = temp_dir.path().join("cache");
        std::fs::write(&source, b"old remote").expect("write source");
        let two_hours_ago = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        std::fs::File::options()
            .write(true)
            .open(&source)
            .and_then(|file| file.set_modified(two_hours_ago))
            .expect("age the source");

        let before = SystemTime::now() - Duration::from_secs(1);
        let cached = cache_once(&source, &cache_dir).await;
        let first = std::fs::metadata(&cached).expect("cached file");
        assert!(first.modified().expect("modified") >= before);

        let reused = cache_once(&source, &cache_dir).await;
        assert_eq!(reused, cached);
        assert_eq!(
            std::fs::metadata(&reused).expect("cached file").ino(),
            first.ino(),
            "the second preview downloaded it again"
        );
    }

    async fn cache_once(source: &Path, cache_dir: &Path) -> PathBuf {
        let (progress, _receiver) = mpsc::unbounded_channel();
        let request = RemotePreviewCacheRequest::new(
            source.to_path_buf(),
            cache_dir.to_path_buf(),
            CancellationToken::new(),
        );
        cache_remote_preview_file(request, progress)
            .await
            .expect("cache preview")
    }

    /// 清理失败不拦预览，但要留下日志事件。
    #[cfg(unix)]
    #[tokio::test]
    async fn a_cache_entry_that_cannot_be_removed_is_logged_and_the_preview_still_works() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tracing_subscriber::layer::{Context, SubscriberExt};

        struct CleanupFailureCounter(Arc<AtomicUsize>);
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CleanupFailureCounter {
            fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
                struct EventName(bool);
                impl tracing::field::Visit for EventName {
                    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                        if field.name() == "event" && value == "remote_preview_cache_cleanup_failed"
                        {
                            self.0 = true;
                        }
                    }
                    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {
                    }
                }
                let mut name = EventName(false);
                event.record(&mut name);
                if name.0 {
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
            }
        }

        let temp_dir = tempdir().expect("temp dir");
        let source = temp_dir.path().join("remote.txt");
        let cache_dir = temp_dir.path().join("cache");
        let stale = cache_dir.join("network-preview-stale");
        tokio::fs::write(&source, b"remote")
            .await
            .expect("write source");
        std::fs::create_dir_all(&stale).expect("create stale entry");
        std::fs::write(stale.join("inner"), b"stale").expect("write stale content");
        std::fs::File::open(&stale)
            .and_then(|directory| directory.set_modified(UNIX_EPOCH + Duration::from_secs(1)))
            .expect("age stale entry");
        std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o555))
            .expect("lock stale entry");
        // root 不受目录权限限制，删得掉就测不出这条路径。
        if std::fs::write(stale.join("probe"), b"").is_ok() {
            std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }

        let failures = Arc::new(AtomicUsize::new(0));
        let subscriber =
            tracing_subscriber::registry().with(CleanupFailureCounter(Arc::clone(&failures)));
        let cached = {
            // 当前线程运行时：清理与日志都在这个线程上，线程内订阅器看得到。
            let _subscriber = tracing::subscriber::set_default(subscriber);
            cache_once(&source, &cache_dir).await
        };
        std::fs::set_permissions(&stale, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(tokio::fs::read(&cached).await.unwrap(), b"remote");
        assert!(failures.load(Ordering::SeqCst) >= 1);
    }

    #[tokio::test]
    async fn budget_cleanup_removes_oldest_until_under_limit() {
        let temp_dir = tempdir().expect("temp dir");
        let cache_dir = temp_dir.path().join("cache");
        tokio::fs::create_dir(&cache_dir)
            .await
            .expect("create cache");
        for (name, size) in [
            ("network-preview-a.bin", 40usize),
            ("network-preview-b.bin", 40usize),
        ] {
            tokio::fs::write(cache_dir.join(name), vec![0u8; size])
                .await
                .expect("write entry");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        tokio::fs::write(cache_dir.join("network-preview-c.bin"), vec![0u8; 40])
            .await
            .expect("write newest");

        enforce_remote_preview_cache_budget_with_limit(&cache_dir, 100)
            .await
            .expect("cleanup");

        let oldest_gone = !tokio::fs::try_exists(cache_dir.join("network-preview-a.bin"))
            .await
            .unwrap_or(true);
        let newest_kept = tokio::fs::try_exists(cache_dir.join("network-preview-c.bin"))
            .await
            .unwrap_or(false);
        assert!(oldest_gone, "最旧文件应按 LRU 顺序被删除");
        assert!(newest_kept, "最新文件必须保留");
    }
}
