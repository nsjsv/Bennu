//! 文件是不是还有谁开着在写。

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;

/// `fcntl` 的 `F_SETSIG`，`libc` 里没有这个名字。
const F_SETSIG: libc::c_int = 10;

/// 有谁开着 `path` 在写。录屏、下载隔好几秒才写一次，光看大小变没变说不准。
///
/// 问法是要一份只读租约：有人开着写时内核不给（`EAGAIN`）。别人的文件、不支持租约的文件系统问不出来，
/// 当没有人在写。
pub fn someone_is_writing(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let descriptor = file.as_raw_fd();
    // 租约马上随文件关掉。这几微秒里要是有人来写，内核会发信号催还，默认的 `SIGIO` 会结束整个进程，
    // 换成没人理也没事的 `SIGURG`；换不成就不问。
    // SAFETY: 描述符开着，两次调用的参数都是整数。
    let refused = unsafe {
        libc::fcntl(descriptor, F_SETSIG, libc::SIGURG) == 0
            && libc::fcntl(descriptor, libc::F_SETLEASE, libc::F_RDLCK as libc::c_int) == -1
    };
    refused && std::io::Error::last_os_error().raw_os_error() == Some(libc::EAGAIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_held_open_for_writing_is_still_being_written() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("录屏.mp4");
        let writer = File::create(&path).unwrap();
        assert!(someone_is_writing(&path));

        drop(writer);
        let _reader = File::open(&path).unwrap();
        assert!(!someone_is_writing(&path), "reading is not writing");
    }
}
