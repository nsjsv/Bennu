//! 本进程所有目录监听共用一个 inotify 实例（一个 notify 监听器、一个线程），按目录分发事件。
//!
//! 原来每监听一个目录就建一个监听器：每个一个线程、一个 inotify 实例。窗格、展开的目录、文件夹树、
//! 属性窗口、规则库……一个普通窗口就有八个（2026-12-09 对比测试：空闲时 8 个 `notify-rs inotify`
//! 线程）；inotify 实例每个用户默认只有 128 个，开几个窗口、展开一棵树就用完，只能退回轮询。

use std::collections::HashMap;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use notify::event::{EventKind, ModifyKind, RenameMode};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use rustix::fs::Access;
use rustix::io::Errno;
use tokio::sync::mpsc;

use super::above::{Above, Levels};
use super::{raw_entry_changes, RawEntryChange};

/// 按交给 inotify 的那条路径记：inotify 对一个目录（同一个 inode）只给一个监听号，notify 只记最后一次
/// 给它的路径、事件都按那条路径报，撤的时候连号一起撤。所以一个目录只监听一次，经别的路径（符号链接）
/// 听同一个目录的听众挂在同一条下面，事件换成它自己的路径再给它（B-032：原来按听众的路径各监听一次，
/// 先开的那边收不到，关掉一边另一边也不再刷新）。
type Watches = HashMap<PathBuf, Watch>;

struct Watch {
    /// 监听时这条路径指着的目录（设备号、inode 号）。经别的路径打开的，是同一个目录就挂过来。
    directory: (u64, u64),
    /// 目录从这条路径上没了：删了的内核随之撤了监听，挪走的上级也在听时 notify 自己撤。删了又建回来的常拿到同一个
    /// inode 号，挪走又挪回来的就是同一个，光比 inode 认不出来，都要重新监听（B-032：原来这条路径还有人听就不再
    /// 监听，新建回来的目录不刷新）。
    gone: bool,
    listeners: Vec<Listener>,
}

impl Watch {
    fn ask_for_rescan(&self) {
        for listener in &self.listeners {
            let _ = listener.sender.send(vec![RawEntryChange::Rescan]);
        }
    }
}

struct Listener {
    id: u64,
    /// 听众自己打开的路径，它收到的变化都按这条路径写。
    path: PathBuf,
    sender: mpsc::UnboundedSender<Vec<RawEntryChange>>,
}

struct WatchHub {
    /// 加、撤 inotify 监听都拿着它排队做，监听哪些目录和 `watches` 里有哪些始终一致。
    /// 拿着它调 `watch`/`unwatch` 时不能拿 `watches`：它们要等 notify 的线程回话，而那个线程分发事件
    /// 时正要拿 `watches`。
    watcher: Mutex<RecommendedWatcher>,
    watches: Arc<Mutex<Watches>>,
    above: Above,
    next_id: AtomicU64,
}

/// 一个目录的一个听众；丢掉就不再收，这个目录没人听了就撤掉 inotify 监听。
pub(super) struct Registration {
    watched: PathBuf,
    id: u64,
    /// 只为持有：丢掉就不再听各级上级。
    _above: Levels,
}

/// 第一次用时建；inotify 建不起来（实例用完）时一直是 `Err`，每个目录各自退回轮询。
static HUB: LazyLock<Result<WatchHub, String>> = LazyLock::new(|| {
    let watches: Arc<Mutex<Watches>> = Arc::default();
    let delivered = Arc::clone(&watches);
    let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        deliver(&mut delivered.lock().expect("watch listeners"), result);
    })
    .map_err(|error| error.to_string())?;
    Ok(WatchHub {
        watcher: Mutex::new(watcher),
        watches,
        above: Above::new().map_err(|error| error.to_string())?,
        next_id: AtomicU64::new(0),
    })
});

/// `directory` 的变化从此送进 `sender`。
pub(super) fn subscribe(
    directory: &Path,
    sender: mpsc::UnboundedSender<Vec<RawEntryChange>>,
) -> notify::Result<Registration> {
    let hub = HUB
        .as_ref()
        .map_err(|error| notify::Error::generic(error))?;
    let id = hub.next_id.fetch_add(1, Ordering::Relaxed);
    answers(directory).map_err(notify::Error::io)?;
    // 先听上级再认目录：认完以后上级才让人换掉的，会要求重新登记。
    let above = hub
        .above
        .follow(directory, id, &sender)
        .map_err(notify::Error::io)?;
    let metadata = std::fs::metadata(directory).map_err(notify::Error::io)?;
    let identity = (metadata.dev(), metadata.ino());
    let mut watcher = hub.watcher.lock().expect("watch hub");
    let heard = hub
        .watches
        .lock()
        .expect("watch listeners")
        .iter()
        .find(|(_, watch)| watch.directory == identity && !watch.gone)
        .map(|(watched, _)| watched.clone());
    let watched = match heard {
        Some(watched) => watched,
        // 没人听这个目录；这条路径上要是还记着别的目录，那个已经删了或者挪走了。挪走的还听得到，它的变化会当成
        // 这条路径上的报来，先撤掉。
        None => {
            unwatch(&mut watcher, directory);
            watcher.watch(directory, RecursiveMode::NonRecursive)?;
            directory.to_path_buf()
        }
    };
    let mut watches = hub.watches.lock().expect("watch listeners");
    let watch = watches.entry(watched.clone()).or_insert_with(|| Watch {
        directory: identity,
        gone: false,
        listeners: Vec::new(),
    });
    watch.directory = identity;
    watch.gone = false;
    watch.listeners.push(Listener {
        id,
        path: directory.to_path_buf(),
        sender,
    });
    Ok(Registration {
        watched,
        id,
        _above: above,
    })
}

/// 先不拿锁碰一下路径，等盘答了再去登记：登记时拿着全进程共用的锁，盘断着就一直拿着，别的文件夹都不刷新、撤不掉。登记要问的
/// （在不在、让不让读）和这里问的一样，刚答过的内核记着几秒，不会再等。
pub(super) fn answers(path: &Path) -> io::Result<()> {
    match rustix::fs::access(path, Access::READ_OK) {
        // 不让读的登记时自己报。
        Ok(()) | Err(Errno::ACCESS) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let Ok(hub) = HUB.as_ref() else {
            return;
        };
        let mut watcher = hub.watcher.lock().expect("watch hub");
        let unheard = {
            let mut watches = hub.watches.lock().expect("watch listeners");
            let Some(watch) = watches.get_mut(&self.watched) else {
                return;
            };
            watch.listeners.retain(|listener| listener.id != self.id);
            let unheard = watch.listeners.is_empty();
            if unheard {
                watches.remove(&self.watched);
            }
            unheard
        };
        if !unheard {
            return;
        }
        unwatch(&mut watcher, &self.watched);
    }
}

/// 撤掉 `directory` 这条路径上的 inotify 监听；没有就算了。
fn unwatch(watcher: &mut RecommendedWatcher, directory: &Path) {
    match watcher.unwatch(directory) {
        Ok(()) => {}
        // 目录删了 notify 自己撤了（找不到）；挪走、卸载了内核撤了（EINVAL）。都已经不在听了。
        Err(error) if is_already_unwatched(&error) => {}
        // 撤不掉不碍着接着听别的，没有要给用户看的：记下来，这个监听一直占着 inotify 的名额。
        Err(error) => tracing::warn!(
            target: "file_core::watch",
            event = "directory_watch_not_removed",
            path = %directory.display(),
            %error,
            "directory watch could not be removed"
        ),
    }
}

fn is_already_unwatched(error: &notify::Error) -> bool {
    match &error.kind {
        notify::ErrorKind::WatchNotFound => true,
        notify::ErrorKind::Io(io) => io.raw_os_error() == Some(libc::EINVAL),
        _ => false,
    }
}

/// 一个事件交给它说到的每个路径所在的目录、和这个路径本身（它就是被监听的目录时）的听众。同一个
/// 变化可能从两个监听来两次（`/a` 和 `/a/b` 都监听时，`/a/b` 的属性变了），听众那边按路径合并。
/// 内核说事件丢了时每个目录都要整个重读。
fn deliver(watches: &mut Watches, result: notify::Result<notify::Event>) {
    let event = match result {
        Ok(event) if !event.need_rescan() => event,
        _ => {
            for watch in watches.values() {
                watch.ask_for_rescan();
            }
            return;
        }
    };
    let moved_away = EventKind::Modify(ModifyKind::Name(RenameMode::From));
    if event.kind.is_remove() || event.kind == moved_away {
        for left in &event.paths {
            if !watches.contains_key(left) {
                continue;
            }
            let below = watches
                .iter_mut()
                .filter(|(path, _)| path.starts_with(left));
            for (path, watch) in below {
                watch.gone = true;
                // 它自己的事件下面会交；下面几层的 notify 也一起撤了，却没有事件说到它们。
                if path != left {
                    watch.ask_for_rescan();
                }
            }
        }
    }
    let mut directories: Vec<&Path> = Vec::with_capacity(event.paths.len() * 2);
    for path in &event.paths {
        for directory in [Some(path.as_path()), path.parent()].into_iter().flatten() {
            if !directories.contains(&directory) {
                directories.push(directory);
            }
        }
    }
    for directory in directories {
        let Some(watch) = watches.get(directory) else {
            continue;
        };
        for listener in &watch.listeners {
            let changes = if listener.path == directory {
                raw_entry_changes(directory, &event)
            } else {
                raw_entry_changes(&listener.path, &rebased(&event, directory, &listener.path))
            };
            if !changes.is_empty() {
                let _ = listener.sender.send(changes);
            }
        }
    }
}

/// 事件里 `watched` 下的路径换成听众自己打开的那条路径下的。
fn rebased(event: &notify::Event, watched: &Path, opened: &Path) -> notify::Event {
    let mut event = event.clone();
    for path in &mut event.paths {
        if let Ok(inside) = path.strip_prefix(watched) {
            *path = opened.join(inside);
        }
    }
    event
}
