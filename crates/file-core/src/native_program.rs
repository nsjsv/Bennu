//! 是不是本机的程序（ELF）。类型库各版本给程序的类型名不一样，直接看文件开头。

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

/// 到 `e_type` 为止。
const HEADER_BYTES: usize = 18;
const BIG_ENDIAN: u8 = 2;
/// 地址写死的程序。
const EXECUTABLE: u16 = 2;
/// 现在编出来的程序都是这一种；动态库也是，靠名字（`.so`）分，由调用方先排除。
const POSITION_INDEPENDENT: u16 = 3;

pub fn is_native_program(path: &Path) -> std::io::Result<bool> {
    // 管道一打开就会一直等着。
    if !std::fs::metadata(path)?.is_file() {
        return Ok(false);
    }
    let mut header = [0; HEADER_BYTES];
    match File::open(path)?.read_exact(&mut header) {
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(false),
        read => read?,
    }
    let kind = [header[16], header[17]];
    let kind = match header[5] {
        BIG_ENDIAN => u16::from_be_bytes(kind),
        _ => u16::from_le_bytes(kind),
    };
    Ok(header.starts_with(b"\x7fELF") && matches!(kind, EXECUTABLE | POSITION_INDEPENDENT))
}

#[cfg(test)]
mod tests {
    use super::is_native_program;

    #[test]
    fn programs_are_told_by_their_header_in_either_byte_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        let is_program = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            is_native_program(&path).unwrap()
        };
        let elf = |order: u8, kind: [u8; 2]| {
            let mut header = b"\x7fELF\x02".to_vec();
            header.push(order);
            header.resize(16, 0);
            header.extend(kind);
            header
        };

        assert!(is_program(&elf(1, [2, 0])));
        assert!(is_program(&elf(1, [3, 0])));
        assert!(is_program(&elf(2, [0, 3])));
        // 目标文件、核心转储也是 ELF，跑不了。
        assert!(!is_program(&elf(1, [1, 0])));
        assert!(!is_program(&elf(1, [4, 0])));
        assert!(!is_program(b"#!/bin/sh\necho a script is not one\n"));
        assert!(!is_program(b"\x7fELF"));
        assert!(!is_native_program(folder.path()).unwrap());
        assert!(is_native_program(&folder.path().join("gone")).is_err());
    }
}
