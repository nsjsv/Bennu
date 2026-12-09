//! 本进程所有目录监听共用一个 inotify 实例（一个 notify 监听器、一个线程），按目录分发事件。
//!
//! 原来每监听一个目录就建一个监听器：每个一个线程、一个 inotify 实例。窗格、展开的目录、文件夹树、
//! 属性窗口、规则库……一个普通窗口就有八个（2026-12-09 对比测试：空闲时 8 个 `notify-rs inotify`
//! 线程）；inotify 实例每个用户默认只有 128 个，开几个窗口、展开一棵树就用完，只能退回轮询。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use super::{raw_entry_changes, RawEntryChange};

type Listeners = HashMap<PathBuf, Vec<(u64, mpsc::UnboundedSender<Vec<RawEntryChange>>)>>;

struct WatchHub {
    /// 加、撤 inotify 监听都拿着它排队做，监听哪些目录和 `listeners` 里有哪些目录始终一致。
    /// 拿着它调 `watch`/`unwatch` 时不能拿 `listeners`：它们要等 notify 的线程回话，而那个线程分发事件
    /// 时正要拿 `listeners`。
    watcher: Mutex<RecommendedWatcher>,
    listeners: Arc<Mutex<Listeners>>,
    next_id: AtomicU64,
}

/// 一个目录的一个听众；丢掉就不再收，这个目录没人听了就撤掉 inotify 监听。
pub(super) struct Registration {
    directory: PathBuf,
    id: u64,
}

/// 第一次用时建；inotify 建不起来（实例用完）时一直是 `Err`，每个目录各自退回轮询。
static HUB: LazyLock<Result<WatchHub, String>> = LazyLock::new(|| {
    let listeners: Arc<Mutex<Listeners>> = Arc::default();
    let delivered = Arc::clone(&listeners);
    let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        deliver(&delivered.lock().expect("watch listeners"), result);
    })
    .map_err(|error| error.to_string())?;
    Ok(WatchHub {
        watcher: Mutex::new(watcher),
        listeners,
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
    let mut watcher = hub.watcher.lock().expect("watch hub");
    let watched = hub
        .listeners
        .lock()
        .expect("watch listeners")
        .contains_key(directory);
    if !watched {
        watcher.watch(directory, RecursiveMode::NonRecursive)?;
    }
    let id = hub.next_id.fetch_add(1, Ordering::Relaxed);
    hub.listeners
        .lock()
        .expect("watch listeners")
        .entry(directory.to_path_buf())
        .or_default()
        .push((id, sender));
    Ok(Registration {
        directory: directory.to_path_buf(),
        id,
    })
}

impl Drop for Registration {
    fn drop(&mut self) {
        let Ok(hub) = HUB.as_ref() else {
            return;
        };
        let mut watcher = hub.watcher.lock().expect("watch hub");
        let unheard = {
            let mut listeners = hub.listeners.lock().expect("watch listeners");
            let Some(heard) = listeners.get_mut(&self.directory) else {
                return;
            };
            heard.retain(|(id, _)| *id != self.id);
            let unheard = heard.is_empty();
            if unheard {
                listeners.remove(&self.directory);
            }
            unheard
        };
        if unheard {
            // 目录已经删了、改名了时 inotify 自己撤了监听，这里报找不到，不用管。
            let _ = watcher.unwatch(&self.directory);
        }
    }
}

/// 一个事件交给它说到的每个路径所在的目录、和这个路径本身（它就是被监听的目录时）的听众。同一个
/// 变化可能从两个监听来两次（`/a` 和 `/a/b` 都监听时，`/a/b` 的属性变了），听众那边按路径合并。
/// 内核说事件丢了时每个目录都要整个重读。
fn deliver(listeners: &Listeners, result: notify::Result<notify::Event>) {
    let event = match result {
        Ok(event) if !event.need_rescan() => event,
        _ => {
            for heard in listeners.values() {
                for (_, sender) in heard {
                    let _ = sender.send(vec![RawEntryChange::Rescan]);
                }
            }
            return;
        }
    };
    let mut directories: Vec<&Path> = Vec::with_capacity(event.paths.len() * 2);
    for path in &event.paths {
        for directory in [Some(path.as_path()), path.parent()].into_iter().flatten() {
            if !directories.contains(&directory) {
                directories.push(directory);
            }
        }
    }
    for directory in directories {
        let Some(heard) = listeners.get(directory) else {
            continue;
        };
        let changes = raw_entry_changes(directory, &event);
        if changes.is_empty() {
            continue;
        }
        for (_, sender) in heard {
            let _ = sender.send(changes.clone());
        }
    }
}
