//! 变化最多的文件夹：服务这次启动以来，每个文件夹里交给索引维护的变化次数。设置的索引页拿它
//! 帮用户看出哪些一直在写的文件夹值得排除。只在内存里，不写库，重启从头算。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use file_search::{BusiestDirectories, BusyDirectory};

/// 记的文件夹条数上限。满了还来新文件夹时顶掉次数最少的那个，新来的从它的次数加一算起
/// （Space-Saving）：内存封顶；常变的文件夹次数远高于被顶掉的，排在前面的次数误差不超过
/// 被顶掉的那个最小次数。
const MAX_TRACKED_DIRECTORIES: usize = 256;

pub(crate) struct BusyDirectories {
    counts: HashMap<PathBuf, u64>,
    since: SystemTime,
}

impl BusyDirectories {
    pub(crate) fn new(since: SystemTime) -> Self {
        Self {
            counts: HashMap::new(),
            since,
        }
    }

    /// 每条交给维护的变化路径给它所在的文件夹记一次。
    pub(crate) fn record(&mut self, changed_paths: &[PathBuf]) {
        for directory in changed_paths.iter().filter_map(|path| path.parent()) {
            self.record_directory(directory);
        }
    }

    fn record_directory(&mut self, directory: &Path) {
        if let Some(count) = self.counts.get_mut(directory) {
            *count += 1;
            return;
        }
        let mut count = 1;
        if self.counts.len() >= MAX_TRACKED_DIRECTORIES {
            let least = self
                .counts
                .iter()
                .min_by_key(|(_, count)| **count)
                .map(|(path, count)| (path.clone(), *count))
                .expect("a full table has a least counted directory");
            self.counts.remove(&least.0);
            count += least.1;
        }
        self.counts.insert(directory.to_path_buf(), count);
    }

    /// 次数最多的前 `limit` 个；次数一样按路径排，每次读到的顺序一样。
    pub(crate) fn busiest(&self, limit: usize) -> BusiestDirectories {
        let mut directories = self
            .counts
            .iter()
            .map(|(path, changes)| BusyDirectory {
                path: path.clone(),
                changes: *changes,
            })
            .collect::<Vec<_>>();
        directories.sort_by(|left, right| {
            right
                .changes
                .cmp(&left.changes)
                .then_with(|| left.path.cmp(&right.path))
        });
        directories.truncate(limit);
        BusiestDirectories {
            since_unix_seconds: self
                .since
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
            directories,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(directory: &str, count: usize) -> Vec<PathBuf> {
        (0..count)
            .map(|index| PathBuf::from(format!("{directory}/file-{index}")))
            .collect()
    }

    #[test]
    fn changes_are_counted_in_the_folder_they_happen_in() {
        let mut busy = BusyDirectories::new(UNIX_EPOCH);
        busy.record(&paths("/home/me/cache", 5));
        busy.record(&paths("/home/me/docs", 2));
        busy.record(&paths("/home/me/cache", 1));

        let busiest = busy.busiest(10);

        assert_eq!(
            busiest.directories,
            [
                BusyDirectory {
                    path: PathBuf::from("/home/me/cache"),
                    changes: 6
                },
                BusyDirectory {
                    path: PathBuf::from("/home/me/docs"),
                    changes: 2
                },
            ]
        );
    }

    #[test]
    fn the_table_stays_bounded_and_keeps_the_busiest_folders() {
        let mut busy = BusyDirectories::new(UNIX_EPOCH);
        busy.record(&paths("/home/me/build", 1_000));
        for index in 0..5_000 {
            busy.record(&[PathBuf::from(format!("/home/me/once-{index}/file"))]);
        }
        busy.record(&paths("/home/me/build", 10));

        assert!(busy.counts.len() <= MAX_TRACKED_DIRECTORIES);
        let busiest = busy.busiest(1);
        assert_eq!(busiest.directories[0].path, PathBuf::from("/home/me/build"));
        assert_eq!(busiest.directories[0].changes, 1_010);
    }

    #[test]
    fn the_answer_says_when_counting_started() {
        let since = UNIX_EPOCH + std::time::Duration::from_secs(1_765_000_000);
        assert_eq!(
            BusyDirectories::new(since).busiest(10),
            BusiestDirectories {
                since_unix_seconds: 1_765_000_000,
                directories: Vec::new(),
            }
        );
    }
}
