//! 一个文件夹里哪些名字算隐藏：点开头的，和它里面 `.hidden` 文件写着的（一行一个，只管这一层）。

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::regular_file::open_regular_file;

const LIST_NAME: &str = ".hidden";

/// 手写的只有几行。大到这样的不是清单：别人给的文件夹里可以放任意大的，读进来白占内存。
const LIST_SIZE_LIMIT: u64 = 256 * 1024;

/// 光看名字就算隐藏的。知道它在哪个真实文件夹里时要问 [`HiddenNames`]：清单里还可能写着别的。
pub fn is_dot_name(name: &OsStr) -> bool {
    name.as_bytes().first() == Some(&b'.')
}

pub(crate) fn is_hidden_list(path: &Path) -> bool {
    path.file_name() == Some(OsStr::new(LIST_NAME))
}

/// `Default` 是没有清单的文件夹：只有点开头的算。
#[derive(Debug, Default)]
pub struct HiddenNames {
    listed: HashSet<OsString>,
}

impl HiddenNames {
    /// 阻塞：一次 `open`，绝大多数文件夹没有清单。读不了的当没有：后果只是写着的那些照常列出来，不能为它让整个
    /// 文件夹打不开。
    pub fn of(folder: &Path) -> Self {
        let path = folder.join(LIST_NAME);
        match read_list(&path) {
            Ok(text) => Self::parse(&text),
            // `folder` 不是文件夹时，列它的那边会说。
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                Self::default()
            }
            Err(error) => {
                tracing::warn!(
                    target: "file_core::hidden_names",
                    event = "hidden_list_unreadable",
                    path = %path.display(),
                    %error,
                    "the list of hidden names cannot be read; only dot names are hidden"
                );
                Self::default()
            }
        }
    }

    /// 名字原样用，前后的空格也是名字的一部分；只去掉行尾的 `\r`（在 Windows 上改过的）。
    fn parse(text: &[u8]) -> Self {
        let lines = text.split(|byte| *byte == b'\n');
        Self {
            listed: lines
                .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
                .filter(|name| !name.is_empty())
                .map(|name| OsStr::from_bytes(name).to_os_string())
                .collect(),
        }
    }

    pub fn includes(&self, name: &OsStr) -> bool {
        is_dot_name(name) || self.listed.contains(name)
    }
}

/// 名叫 `.hidden` 的文件夹、管道不是清单，当空的。
fn read_list(path: &Path) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    let Some(file) = open_regular_file(path)? else {
        return Ok(text);
    };
    if file.metadata()?.len() > LIST_SIZE_LIMIT {
        return Err(ErrorKind::FileTooLarge.into());
    }
    file.take(LIST_SIZE_LIMIT).read_to_end(&mut text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(folder: &Path, names: &[&str]) -> Vec<bool> {
        let hidden_names = HiddenNames::of(folder);
        names
            .iter()
            .map(|name| hidden_names.includes(OsStr::new(name)))
            .collect()
    }

    #[test]
    fn only_whole_names_written_in_the_list_are_hidden_beside_dot_names() {
        let folder = tempfile::tempdir().unwrap();
        let names = ["Public", "Public2", "中文 目录", "note.txt", ".ssh", ""];
        assert_eq!(
            hidden(folder.path(), &names),
            [false, false, false, false, true, false]
        );

        std::fs::write(
            folder.path().join(LIST_NAME),
            "Public\n中文 目录\r\n\nnote.txt",
        )
        .unwrap();

        assert_eq!(
            hidden(folder.path(), &names),
            [true, false, true, true, true, false]
        );
    }

    #[test]
    fn names_that_are_not_utf8_can_be_listed() {
        let hidden_names = HiddenNames::parse(b"caf\xe9\n");
        assert!(hidden_names.includes(OsStr::from_bytes(b"caf\xe9")));
        assert!(!hidden_names.includes(OsStr::new("caf")));
    }

    /// 别人给的文件夹里可以放任何东西：管道不能把打开文件夹卡住，巨大的不读进内存。
    #[test]
    fn what_is_not_a_small_regular_file_is_no_list() {
        let pipe = tempfile::tempdir().unwrap();
        let path = pipe.path().join(LIST_NAME);
        rustix::fs::mkfifoat(rustix::fs::CWD, &path, rustix::fs::Mode::RWXU).unwrap();
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join(LIST_NAME)).unwrap();
        let huge = tempfile::tempdir().unwrap();
        let text = "a\n".repeat(LIST_SIZE_LIMIT as usize);
        std::fs::write(huge.path().join(LIST_NAME), text).unwrap();

        for place in [&pipe, &folder, &huge] {
            assert_eq!(hidden(place.path(), &["a", ".a"]), [false, true]);
        }
    }
}
