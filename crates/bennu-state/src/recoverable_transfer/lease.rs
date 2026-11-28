//! 可恢复任务的锁：库旁边只有一个锁文件 `<库>.lock`，每把锁是其中一个字节的 OFD 记录锁——
//! 偏移 0 是恢复协调者，偏移 N 是任务 N（任务 id 自增、从 1 起、不复用）。
//!
//! OFD 锁属于打开的文件描述：每把锁自己打开一次文件，同一进程里的两把也互斥；关掉文件即放锁，
//! 进程退出时内核放。没有用「每个任务一个锁文件」：文件永远删不掉——做完删文件时，等着的进程
//! 可能已经打开了旧文件，第三个进程新建的同名文件是另一把锁，两边会同时跑同一个任务。

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::{fcntl, FcntlArg};
use nix::libc;

use crate::{StoreError, StoreResult};

#[derive(Debug)]
pub struct RecoverableTaskRunnerLease {
    pub(super) _lock_file: File,
}

#[derive(Debug)]
pub struct RecoverableRestoreCoordinatorLease {
    pub(super) _lock_file: File,
}

#[derive(Debug)]
pub struct ClaimedRecoverableTask {
    pub task_id: u64,
    pub runner_lease: RecoverableTaskRunnerLease,
}

pub(super) const RESTORE_COORDINATOR_LOCK: u64 = 0;

pub(super) fn try_acquire_lock(database_path: &Path, lock: u64) -> StoreResult<Option<File>> {
    let lock_file = open_lock_file(database_path)?;
    match fcntl(
        lock_file.as_raw_fd(),
        FcntlArg::F_OFD_SETLK(&exclusive_byte(lock)?),
    ) {
        Ok(_) => Ok(Some(lock_file)),
        Err(Errno::EAGAIN | Errno::EACCES) => Ok(None),
        Err(error) => Err(lock_error(error)),
    }
}

/// 阻塞到锁的持有者放手（进程退出时内核自动放），拿到后随即放掉。
pub(super) fn wait_for_lock_release(database_path: &Path, lock: u64) -> StoreResult<()> {
    let lock_file = open_lock_file(database_path)?;
    let byte = exclusive_byte(lock)?;
    loop {
        match fcntl(lock_file.as_raw_fd(), FcntlArg::F_OFD_SETLKW(&byte)) {
            Ok(_) => return Ok(()),
            Err(Errno::EINTR) => {}
            Err(error) => return Err(lock_error(error)),
        }
    }
}

/// 旧版本每个任务一个锁文件、协调者另一个，从来不删。拿得到锁的才删：拿不到说明还有旧版本进程在用。
/// 删不掉的留着下次再试——它们只是空文件，留着不影响任何事。
pub(crate) fn remove_legacy_lock_files(database_path: &Path) {
    let (Some(directory), Some(database_name)) =
        (database_path.parent(), database_path.file_name())
    else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let database_name = database_name.to_string_lossy();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(suffix) = name
            .to_str()
            .and_then(|name| name.strip_prefix(&*database_name))
        else {
            continue;
        };
        let legacy = suffix == ".restore-coordinator.lock"
            || suffix
                .strip_prefix(".task-")
                .and_then(|rest| rest.strip_suffix(".runner.lock"))
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()));
        if !legacy {
            continue;
        }
        let path = entry.path();
        let Ok(file) = File::open(&path) else {
            continue;
        };
        if rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

pub(crate) fn lock_file_path(database_path: &Path) -> PathBuf {
    let mut file_name = database_path
        .file_name()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| OsString::from("bennu-state"));
    file_name.push(".lock");
    database_path.with_file_name(file_name)
}

fn exclusive_byte(lock: u64) -> StoreResult<libc::flock> {
    let start = i64::try_from(lock)
        .map_err(|_| StoreError::InvalidRecoverableOperation("lock offset exceeds file offsets"))?;
    Ok(libc::flock {
        l_type: libc::F_WRLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: start,
        l_len: 1,
        // OFD 锁要求为 0。
        l_pid: 0,
    })
}

fn open_lock_file(database_path: &Path) -> StoreResult<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_file_path(database_path))?)
}

fn lock_error(error: Errno) -> StoreError {
    StoreError::Io(std::io::Error::from(error))
}
