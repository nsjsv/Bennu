//! 内核不报的变化隔一会儿自己看：网络文件夹里别的电脑改的（inotify 只知道经过本机内核的改动），和 inotify 名额用完时
//! 的所有变化。每次只看一眼文件夹自己的时间，变了就列一遍名字，和上次的比，只报多出来的、少了的：整个重读要把没变的
//! 几千个文件经网络再问一遍。时间没变的也隔一阵列一遍：有的盘（rclone、对象存储）文件夹时间不跟着里面的变，网络盘的时间
//! 还常只记到秒，同一秒里列过之后又来的看不出来。已有文件的内容变没变看不出来，这种要用户自己刷新。

use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::task::spawn_blocking;
use tokio::time::sleep;

use super::RawEntryChange;

/// inotify 用不了时隔多久看一眼：只 stat 一个本机的文件夹，代价很小。
pub(super) const WITHOUT_NOTIFY_INTERVAL: Duration = Duration::from_millis(500);
/// 网络文件夹隔多久看一眼：一次来回，慢的网也不忙。
pub(super) const REMOTE_INTERVAL: Duration = Duration::from_secs(5);
/// 打开以后头一眼最多等这么久：在这之前变了的不知道原来有什么，只能整个重读。马上就走开的文件夹不看。
const FIRST_LOOK: Duration = Duration::from_secs(1);
/// 列一遍名字花了多久，下次列之前就至少歇这么多倍：一直有人往里写的大文件夹，不能一直在列。
const REST_WHILE_CHANGING: u32 = 20;
/// 文件夹时间没变时歇得更久：几百个文件的每次都顺手列一遍，几万个的几分钟一遍。
const REST_WHILE_STILL: u32 = 200;

/// 别处改了内核不知道的文件系统（`statfs` 的类型号，见 `linux/magic.h`）。FUSE 里也有只在本机的，多看一眼不碍事。
const REMOTE_FILESYSTEMS: [u32; 9] = [
    0x6969,      // NFS
    0x517B,      // SMB
    0xFF53_4D42, // CIFS
    0xFE53_4D42, // SMB2
    0x6573_5546, // FUSE：GVfs、sshfs、rclone
    0x5346_414F, // AFS
    0x00C3_6400, // Ceph
    0x0102_1997, // 9P：虚拟机的共享文件夹
    0x786F_4256, // VirtualBox 的共享文件夹
];

/// 要不要隔一会儿看一眼 `directory`：在网络盘上的要。会等网络。
pub(super) fn changes_elsewhere(directory: &Path) -> bool {
    match rustix::fs::statfs(directory) {
        Ok(filesystem) => REMOTE_FILESYSTEMS.contains(&(filesystem.f_type as u32)),
        // 刚刚还 stat 得到，问不出是什么盘的多半是网络盘断着：看着，连上了好知道。
        Err(_) => true,
    }
}

/// 文件夹本身的身份与时间：条目增删改名会改 mtime/ctime，换了一个文件夹会改 dev/ino。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DirectoryStamp {
    identity: (u64, u64),
    modified: (i64, i64),
    changed: (i64, i64),
}

impl DirectoryStamp {
    fn read(directory: &Path) -> io::Result<Self> {
        let metadata = std::fs::symlink_metadata(directory)?;
        Ok(Self {
            identity: (metadata.dev(), metadata.ino()),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

/// 每隔 `every` 看一眼 `directory`，和上次不一样的交给 `changes`。
pub(super) async fn poll_directory(
    directory: PathBuf,
    mut seen: Seen,
    every: Duration,
    changes: mpsc::UnboundedSender<Vec<RawEntryChange>>,
) {
    sleep(every.min(FIRST_LOOK)).await;
    loop {
        let path = directory.clone();
        let looked = spawn_blocking(move || {
            let found = seen.look_again(&path);
            (seen, found)
        });
        let (looked, found) = looked.await.expect("看一眼文件夹不会崩");
        seen = looked;
        // 没人听了：监视器丢了，这个任务马上也会被停掉。
        if !found.is_empty() && changes.send(found).is_err() {
            return;
        }
        sleep(every).await;
    }
}

/// 上次看到的。
pub(super) struct Seen {
    /// 读不到（被删、断开、没权限）是 `None`：和读到的不一样，也算变了。
    stamp: Option<DirectoryStamp>,
    /// 还没列过、上次列不出来时没有。刚打开时不列：多半看一眼就走。
    listing: Option<Listing>,
    /// inotify 报的（用不了时一直是空的）：那些已经交出去了，这里记进名字，不再报一遍。
    observed: mpsc::UnboundedReceiver<Vec<RawEntryChange>>,
}

/// 列出来的名字，和什么时候列完的、花了多久。
struct Listing {
    names: HashSet<OsString>,
    finished: Instant,
    took: Duration,
}

impl Listing {
    fn read(directory: &Path) -> io::Result<Self> {
        let began = Instant::now();
        let names = std::fs::read_dir(directory)?
            .map(|entry| Ok(entry?.file_name()))
            .collect::<io::Result<_>>()?;
        Ok(Self {
            names,
            finished: Instant::now(),
            took: began.elapsed(),
        })
    }

    fn rested(&self, times: u32) -> bool {
        self.finished.elapsed() >= self.took * times
    }
}

impl Seen {
    pub(super) fn now(
        directory: &Path,
        observed: mpsc::UnboundedReceiver<Vec<RawEntryChange>>,
    ) -> io::Result<Self> {
        Ok(Self {
            stamp: Some(DirectoryStamp::read(directory)?),
            listing: None,
            observed,
        })
    }

    /// 和上次比有什么不一样。没有上次的名字可比，只能说要整个重读。
    fn look_again(&mut self, directory: &Path) -> Vec<RawEntryChange> {
        while let Ok(observed) = self.observed.try_recv() {
            self.follow(directory, observed);
        }
        let stamp = DirectoryStamp::read(directory).ok();
        let changed = stamp != self.stamp;
        let rest = match changed {
            true => REST_WHILE_CHANGING,
            false => REST_WHILE_STILL,
        };
        // 还没歇够：时间不记下，下次看到的还是变了。
        if self
            .listing
            .as_ref()
            .is_some_and(|listing| !listing.rested(rest))
        {
            return Vec::new();
        }
        self.stamp = stamp;
        // 列不出来也报要重读：真正的错误由重读说给用户。
        let listing = Listing::read(directory).ok();
        let known = std::mem::replace(&mut self.listing, listing);
        match (known, &self.listing) {
            (Some(Listing { names: known, .. }), Some(Listing { names, .. })) => {
                let gone = known.difference(names).map(|name| directory.join(name));
                let new = names.difference(&known).map(|name| directory.join(name));
                let gone = gone.map(RawEntryChange::Removed);
                gone.chain(new.map(RawEntryChange::Added)).collect()
            }
            (None, _) | (_, None) if changed => vec![RawEntryChange::Rescan],
            (None, _) | (_, None) => Vec::new(),
        }
    }

    fn follow(&mut self, directory: &Path, observed: Vec<RawEntryChange>) {
        let Some(Listing { names, .. }) = &mut self.listing else {
            return;
        };
        let name_here = |path: PathBuf| match path.parent() == Some(directory) {
            true => path.file_name().map(OsString::from),
            false => None,
        };
        for change in observed {
            let (gone, new) = match change {
                RawEntryChange::Added(path) => (None, name_here(path)),
                RawEntryChange::Removed(path) => (name_here(path), None),
                RawEntryChange::Renamed(from, to) => (name_here(from), name_here(to)),
                RawEntryChange::ContentChanged(_) | RawEntryChange::Rescan => (None, None),
            };
            if let Some(gone) = gone {
                names.remove(&gone);
            }
            names.extend(new);
        }
    }
}

#[cfg(test)]
#[path = "poll_tests.rs"]
mod tests;
