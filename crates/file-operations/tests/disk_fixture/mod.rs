//! 真的盘上跑的测试（盘写满、盘被拔掉）共用的东西。

use std::fs;
use std::path::{Path, PathBuf};

use file_core::TransferConflictStrategy;
use file_operations::QueuedTransfer;

/// 压不小的内容，压缩那几个也放不下。
pub fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut bytes = Vec::with_capacity(length + 8);
    while bytes.len() < length {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(length);
    bytes
}

pub fn listed(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap();
            found.push(relative.to_str().unwrap().to_owned());
            if path.is_dir() && !path.is_symlink() {
                folders.push(path);
            }
        }
    }
    found.sort();
    found
}

pub fn replacing(source: PathBuf, target: PathBuf) -> QueuedTransfer {
    QueuedTransfer {
        conflict_strategy: TransferConflictStrategy::Replace,
        ..QueuedTransfer::new(source, target)
    }
}

/// 这几个文件都和放进去的时候一样。
pub fn assert_whole(folder: &Path, names: &[String], expected: &[u8]) {
    for name in names {
        assert!(
            fs::read(folder.join(name)).unwrap() == expected,
            "{name} 不完整"
        );
    }
}
