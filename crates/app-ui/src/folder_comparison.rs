//! 比较两个文件夹，只看它们自己列着的，不往里面的文件夹走：每一边挑出只有它有的、比另一边新的。会读盘，只在后台线程
//! 调用。

use bennu_localization::io_error_text;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use file_core::{DirectoryEntry, FileKind};

/// 修改时间差这么多以内算同一时刻：U 盘常用的 FAT 只记到偶数秒。
const SAME_MOMENT: Duration = Duration::from_secs(2);

/// 每一边要选中的第几项，从小到大。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FolderDifferences {
    pub(crate) first: Vec<usize>,
    pub(crate) second: Vec<usize>,
}

/// 分得出新旧、一样不一样的那些事。现读，不用列表上的：接着用户会照着它覆盖文件。
#[derive(PartialEq, Eq)]
enum Contents {
    File {
        size: u64,
        modified: SystemTime,
    },
    Link(PathBuf),
    /// 文件夹（里面的不比）、设备、管道：名字和种类一样就算一样。
    Unread,
}

enum Verdict {
    Same,
    FirstNewer,
    SecondNewer,
    /// 不一样，又说不出谁新：两边都选中，让用户自己看。
    Differs,
}

/// 名字一样的才放在一起比。有一个读不了就整个算没比成，不拿猜的结果给用户。
pub(crate) fn compare_folders(
    first: &[DirectoryEntry],
    second: &[DirectoryEntry],
) -> Result<FolderDifferences, String> {
    let mut only_in_second: HashMap<&OsStr, usize> = second
        .iter()
        .enumerate()
        .map(|(position, entry)| (entry.name(), position))
        .collect();
    let mut differences = FolderDifferences::default();
    let mut shared = Vec::new();
    for (position, entry) in first.iter().enumerate() {
        match only_in_second.remove(entry.name()) {
            Some(other) if second[other].kind() == entry.kind() => shared.push((position, other)),
            Some(other) => {
                differences.first.push(position);
                differences.second.push(other);
            }
            None => differences.first.push(position),
        }
    }
    differences.second.extend(only_in_second.into_values());

    let read_all = |entries: Vec<&DirectoryEntry>| {
        let contents = entries.into_iter().map(read_contents);
        contents.collect::<Result<Vec<_>, _>>()
    };
    // 两边常常在两块盘上，各读各的。
    let (first_contents, second_contents) = thread::scope(|scope| {
        let of_first = shared.iter().map(|(position, _)| &first[*position]);
        let of_second = shared.iter().map(|(_, position)| &second[*position]);
        let (of_first, of_second) = (of_first.collect(), of_second.collect());
        let second_read = scope.spawn(move || read_all(of_second));
        let first_read = read_all(of_first);
        (first_read, second_read.join().expect("读文件信息不会崩"))
    });
    let contents = first_contents?.into_iter().zip(second_contents?);
    for ((position, other), (contents, other_contents)) in shared.into_iter().zip(contents) {
        let (first_chosen, second_chosen) = match judge(&contents, &other_contents) {
            Verdict::Same => (false, false),
            Verdict::FirstNewer => (true, false),
            Verdict::SecondNewer => (false, true),
            Verdict::Differs => (true, true),
        };
        differences.first.extend(first_chosen.then_some(position));
        differences.second.extend(second_chosen.then_some(other));
    }
    differences.first.sort_unstable();
    differences.second.sort_unstable();
    Ok(differences)
}

fn judge(first: &Contents, second: &Contents) -> Verdict {
    if first == second {
        return Verdict::Same;
    }
    let (
        Contents::File { size, modified },
        Contents::File {
            size: other_size,
            modified: other_modified,
        },
    ) = (first, second)
    else {
        return Verdict::Differs;
    };
    match modified.duration_since(*other_modified) {
        Ok(ahead) if ahead > SAME_MOMENT => Verdict::FirstNewer,
        Err(behind) if behind.duration() > SAME_MOMENT => Verdict::SecondNewer,
        Ok(_) | Err(_) if size == other_size => Verdict::Same,
        Ok(_) | Err(_) => Verdict::Differs,
    }
}

fn read_contents(entry: &DirectoryEntry) -> Result<Contents, String> {
    let read = match entry.kind() {
        FileKind::File => file_contents(entry.path()),
        FileKind::Symlink => fs::read_link(entry.path()).map(Contents::Link),
        FileKind::Directory | FileKind::Other => Ok(Contents::Unread),
    };
    read.map_err(|error| format!("{}: {}", entry.path().display(), io_error_text(&error)))
}

fn file_contents(path: &Path) -> io::Result<Contents> {
    let metadata = fs::symlink_metadata(path)?;
    Ok(Contents::File {
        size: metadata.len(),
        modified: metadata.modified()?,
    })
}

#[cfg(test)]
#[path = "folder_comparison_tests.rs"]
mod tests;
