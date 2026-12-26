//! 把一串名字交给外部工具。

use std::ffi::OsStr;
use std::io::{self, Seek, Write};
use std::process::Stdio;

/// 一条命令行里名字的总长上限。内核的上限（连环境变量一般 2 MiB）留一半余地。
pub(crate) const MOST_ARGUMENT_BYTES: usize = 1024 * 1024;

/// 一个名字在命令行里占多少：结尾的 0 和指向它的指针也算。
pub(crate) fn argument_bytes(name: &OsStr) -> usize {
    name.len() + 1 + size_of::<usize>()
}

/// 工具从标准输入读到 `names`。放在没有名字的临时文件里，不用另起一个任务边写边喂，也不用收拾。
pub(crate) fn names_on_stdin(names: &[u8]) -> io::Result<Stdio> {
    let mut file = tempfile::tempfile()?;
    file.write_all(names)?;
    file.rewind()?;
    Ok(file.into())
}
