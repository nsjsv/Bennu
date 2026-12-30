//! 听着的目录和它的各级上级被挪走、换掉、连盘一起卸下了没有。`hub` 的监听只报目录里面和它自己的事，上级挪走时一声不响，
//! 列表就停在老样子（B-109）；目录是盘的最上面一层时，盘卸了内核撤掉监听，notify 也不往外说（2026-12-30：拔掉 U 盘，
//! 窗口还列着里面的文件）。每一级只问「你自己还在不在」，里面怎么变内核都不报，平时一次都不醒。上级不交给 notify：它听
//! 一个目录就连里面的变化一起报，家目录、`/tmp` 会一直响。

use std::collections::{HashMap, HashSet};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

use super::hub::answers;
use super::{RawChangeSender, RawEntryChange};

/// 按监听号记着它下面在听的各处。一级上级（同一个 inode）不管多少处在听，内核只给一个号。
type Below = HashMap<i32, HashMap<u64, RawChangeSender>>;

pub(super) struct Above {
    inotify: Arc<OwnedFd>,
    /// 加、撤监听时也拿着：内核给了号、还没记下时来的事件，读的线程等记好了再找。
    below: Arc<Mutex<Below>>,
}

/// 一处在听的上级；丢掉就不再听，没人要的那几级从内核撤掉。
pub(super) struct Levels {
    above: &'static Above,
    id: u64,
    watched: HashSet<i32>,
}

impl Above {
    pub(super) fn new() -> io::Result<Self> {
        let inotify = Arc::new(inotify::init(CreateFlags::CLOEXEC)?);
        let below = Arc::<Mutex<Below>>::default();
        let (events, heard) = (Arc::clone(&inotify), Arc::clone(&below));
        thread::Builder::new()
            .name("watch-above".to_owned())
            .spawn(move || deliver(&events, &heard))?;
        Ok(Self { inotify, below })
    }

    /// `directory` 自己、它的哪一级上级没了，都要求 `sender` 那边重读。
    pub(super) fn follow(
        &'static self,
        directory: &Path,
        id: u64,
        sender: &RawChangeSender,
    ) -> io::Result<Levels> {
        let real = std::fs::canonicalize(directory)?;
        // 经符号链接打开的，链接换了、它指到的那一串挪了都算。根挪不走。
        let levels: HashSet<&Path> = directory
            .ancestors()
            .chain(real.ancestors())
            .filter(|level| level.parent().is_some())
            .collect();
        let moved = WatchFlags::MOVE_SELF | WatchFlags::DELETE_SELF | WatchFlags::DONT_FOLLOW;
        // 排在 `below` 前面：半路失败时先放开锁，它再把听上的几级撤掉。
        let mut followed = Levels {
            above: self,
            id,
            watched: HashSet::with_capacity(levels.len()),
        };
        for level in &levels {
            answers(level)?;
        }
        let mut below = self.below.lock().expect("folders above");
        for level in levels {
            let descriptor = match inotify::add_watch(&self.inotify, level, moved) {
                Ok(descriptor) => descriptor,
                // 只让穿过去、不让读的上级，内核不给听：少听这一级，别的照听。
                Err(Errno::ACCESS) => continue,
                Err(error) => return Err(error.into()),
            };
            let listeners = below.entry(descriptor).or_default();
            listeners.insert(id, sender.clone());
            followed.watched.insert(descriptor);
        }
        Ok(followed)
    }
}

impl Drop for Levels {
    fn drop(&mut self) {
        let mut below = self.above.below.lock().expect("folders above");
        for descriptor in &self.watched {
            // 没有这个号了：那一级已经删了，内核撤了监听。
            let Some(listeners) = below.get_mut(descriptor) else {
                continue;
            };
            listeners.remove(&self.id);
            if listeners.is_empty() {
                below.remove(descriptor);
                // 刚好这时删了的，内核先撤了，这里报没有这个号：都是不在听了。
                let _ = inotify::remove_watch(&self.above.inotify, *descriptor);
            }
        }
    }
}

fn deliver(inotify: &OwnedFd, below: &Mutex<Below>) {
    let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
    let mut events = inotify::Reader::new(inotify, &mut buffer);
    loop {
        let event = match events.next() {
            Ok(event) => event,
            Err(Errno::INTR) => continue,
            Err(error) => panic!("读自己的 inotify 不会失败：{error}"),
        };
        let mut below = below.lock().expect("folders above");
        if event.events().contains(ReadFlags::QUEUE_OVERFLOW) {
            below.values().for_each(ask_for_rescan);
        } else if event.events().contains(ReadFlags::IGNORED) {
            // 内核撤了（删了、盘卸了），这个号不再用。
            if let Some(listeners) = below.remove(&event.wd()) {
                ask_for_rescan(&listeners);
            }
        } else if let Some(listeners) = below.get(&event.wd()) {
            ask_for_rescan(listeners);
        }
    }
}

fn ask_for_rescan(listeners: &HashMap<u64, RawChangeSender>) {
    for sender in listeners.values() {
        // 那边刚好不听了，登记马上就撤。
        let _ = sender.send(vec![RawEntryChange::Rescan]);
    }
}
