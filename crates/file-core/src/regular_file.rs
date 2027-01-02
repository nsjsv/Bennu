//! 打开别人的文件夹里也可能有的小文件（`.directory`、`.hidden`）。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// 不是普通文件的是 `None`。不阻塞地打开：这个名字可以是管道，照常打开会一直等有人写，这一屏剩下的条目都读不到；
/// 也可以指向终端，不能让它成了本进程的控制终端。
pub(crate) fn open_regular_file(path: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    let is_regular = file.metadata()?.is_file();
    Ok(is_regular.then_some(file))
}
