//! 再开一个窗口默认是另起一个进程，有些事同一个用户却只能有一个进程做：互传的接收（端口、设备身份都只有
//! 一份）、自己跑的规则（几个进程一起跑，一个文件会被处理几遍）。拿到锁的做；别的等着，它退出（崩溃也
//! 一样，内核会放锁）时马上接手。
//!
//! 不用桌面激活的 D-Bus 名字：它只在启动时争一次，主实例退出后剩下的窗口不会接手。

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::sync::Arc;

use futures::SinkExt;

use crate::model::Message;
use crate::subscription::Subscription;

/// 等锁的线程只阻塞在一个系统调用上，用不着默认的 2 MiB 栈。
const WAITER_STACK_SIZE: usize = 64 * 1024;

/// 拿着就是这个进程来做；文件关掉（进程退出）锁就放了。
#[derive(Debug)]
pub(crate) struct SoleProcessLock {
    _file: File,
}

type LockTaken = fn(Result<Arc<SoleProcessLock>, String>) -> Message;

impl SoleProcessLock {
    /// 不等：别的进程拿着就是 `None`。`name` 是应用数据目录里的锁文件名。
    pub(crate) fn try_take(name: &str) -> io::Result<Option<Self>> {
        let file = open_lock_file(name)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(path: &Path) -> Self {
        Self {
            _file: open_existing_or_new(path).unwrap(),
        }
    }
}

/// 等到拿着锁的进程退出，拿到了就发 `taken`。
pub(crate) fn sole_process_subscription(
    name: &'static str,
    taken: LockTaken,
) -> Subscription<Message> {
    Subscription::run_with((name, taken), wait_for_lock)
}

/// 阻塞等锁放在单独的线程：tokio 的阻塞线程池在运行时关闭时要等它跑完，那样等着锁的
/// 窗口就关不掉了。订阅没了线程还在等，等到时没人收，锁随文件关掉立刻放回去。
fn wait_for_lock(
    &(name, taken): &(&'static str, LockTaken),
) -> impl futures::Stream<Item = Message> + 'static {
    bennu_ui_types::stream::channel(1, async move |mut output| {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name(name.to_owned())
            .stack_size(WAITER_STACK_SIZE)
            .spawn(move || {
                let _ =
                    sender.send(open_lock_file(name).and_then(|file| file.lock().map(|()| file)));
            });
        let acquired = match spawned {
            Ok(_) => receiver
                .await
                .unwrap_or_else(|_| Err(io::Error::other("the lock waiter stopped"))),
            Err(error) => Err(error),
        };
        let lock = acquired
            .map(|file| Arc::new(SoleProcessLock { _file: file }))
            .map_err(|error| error.to_string());
        // 收的那头没了就是窗口在关，锁随文件放掉。
        let _ = output.send(taken(lock)).await;
        std::future::pending::<()>().await;
    })
}

fn open_lock_file(name: &str) -> io::Result<File> {
    let folder = file_core::app_dirs::app_data_dir();
    std::fs::create_dir_all(&folder)?;
    open_existing_or_new(&folder.join(name))
}

/// 锁文件只当锁用，里面不写东西；不能截断，别的进程可能正锁着它。
fn open_existing_or_new(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_holder_at_a_time_and_the_next_one_gets_it_when_the_holder_closes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("one.lock");

        let holder = open_existing_or_new(&path).unwrap();
        holder.try_lock().unwrap();
        // 另一次打开（另一个进程同理）拿不到。
        let second = open_existing_or_new(&path).unwrap();
        assert!(matches!(second.try_lock(), Err(TryLockError::WouldBlock)));

        drop(holder);
        second.try_lock().unwrap();
    }
}
