use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use file_core::DirectoryEntry;

use super::DirectoryEntrySnapshot;

/// 动手做事时作用的那几个，按显示的先后：哪份快照里的哪几段。拿到它不用逐项看，全选十万个也是一下；
/// 要路径的带着它去后台取。
#[derive(Debug, Clone, Default)]
pub(crate) struct OperationTargets {
    listings: Vec<DirectoryEntrySnapshot>,
    /// 在 `listings` 的第几份里，从第几个到第几个。
    runs: Vec<(u32, Range<u32>)>,
}

impl OperationTargets {
    /// `listing` 里的全部。
    pub(crate) fn all_of(listing: &DirectoryEntrySnapshot) -> Self {
        let mut targets = Self::default();
        targets.push(listing, 0..listing.len());
        targets
    }

    /// 接在最后面：`listing` 里的这一段。
    pub(crate) fn push(&mut self, listing: &DirectoryEntrySnapshot, indices: Range<usize>) {
        if indices.is_empty() {
            return;
        }
        if self
            .listings
            .last()
            .is_none_or(|last| last.revision() != listing.revision())
        {
            self.listings.push(listing.clone());
        }
        let listing = self.listings.len() as u32 - 1;
        let (start, end) = (indices.start as u32, indices.end as u32);
        match self.runs.last_mut() {
            Some((last, run)) if *last == listing && run.end == start => run.end = end,
            _ => self.runs.push((listing, start..end)),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.runs.iter().map(|(_, run)| run.len()).sum()
    }

    pub(crate) fn entries(&self) -> impl DoubleEndedIterator<Item = &DirectoryEntry> + '_ {
        self.runs.iter().flat_map(|(listing, run)| {
            &self.listings[*listing as usize][run.start as usize..run.end as usize]
        })
    }

    /// 按显示的先后第 `index` 个。
    pub(crate) fn get(&self, mut index: usize) -> Option<&DirectoryEntry> {
        for (listing, run) in &self.runs {
            if index < run.len() {
                return Some(&self.listings[*listing as usize][run.start as usize + index]);
            }
            index -= run.len();
        }
        None
    }

    /// 只留 `keep` 说要的。逐个看，几万个的在后台做。
    pub(crate) fn only(&self, keep: impl Fn(&DirectoryEntry) -> bool) -> Self {
        let mut kept = Self::default();
        for (listing, run) in &self.runs {
            let listing = &self.listings[*listing as usize];
            for index in run.start as usize..run.end as usize {
                if keep(&listing[index]) {
                    kept.push(listing, index..index + 1);
                }
            }
        }
        kept
    }

    /// `path` 是不是其中一个。
    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.listings.iter().zip(0..).any(|(listing, index)| {
            let may_list = listing
                .directory()
                .is_none_or(|directory| path.parent() == Some(directory));
            let position = may_list.then(|| listing.position(path)).flatten();
            position.is_some_and(|position| {
                let mut runs = self.runs_in(index);
                runs.any(|run| run.contains(&(position as u32)))
            })
        })
    }

    /// 第 `listing` 份快照里的那几段。
    fn runs_in(&self, listing: u32) -> impl Iterator<Item = &Range<u32>> + '_ {
        let runs = self.runs.iter().filter(move |(of, _)| *of == listing);
        runs.map(|(_, run)| run)
    }

    /// 只留直接在 `directory` 里的。
    pub(crate) fn directly_in(&self, directory: &Path) -> Self {
        let mut inside = Self::default();
        for (listing, run) in &self.runs {
            let listing = &self.listings[*listing as usize];
            let run = run.start as usize..run.end as usize;
            match listing.directory() {
                Some(listed) if listed == directory => inside.push(listing, run),
                Some(_) => {}
                None => run
                    .filter(|&index| listing[index].path().parent() == Some(directory))
                    .for_each(|index| inside.push(listing, index..index + 1)),
            }
        }
        inside
    }

    /// 都已经在 `directory` 里了：不是直接在那里，就是装着它的文件夹也在这里面。目录的列表一份一份地看；混着好几个
    /// 文件夹的（搜索结果）逐个看，看到不在的那一个为止。
    pub(crate) fn already_in(&self, directory: &Path) -> bool {
        let stays = |folder: &Path| {
            folder == directory || folder.ancestors().any(|around| self.contains(around))
        };
        self.listings
            .iter()
            .zip(0..)
            .all(|(listing, index)| match listing.directory() {
                Some(listed) => stays(listed),
                None => self.runs_in(index).all(|run| {
                    let chosen = &listing[run.start as usize..run.end as usize];
                    chosen
                        .iter()
                        .all(|entry| entry.path().parent().is_some_and(stays))
                }),
            })
    }

    /// 有没有在 `folder` 里面的，或者就是它。
    pub(crate) fn any_within(&self, folder: &Path) -> bool {
        let of_mixed = |listing: &DirectoryEntrySnapshot, index| {
            self.runs_in(index).any(|run| {
                let chosen = &listing[run.start as usize..run.end as usize];
                chosen.iter().any(|entry| entry.path().starts_with(folder))
            })
        };
        let listed_there =
            self.listings
                .iter()
                .zip(0..)
                .any(|(listing, index)| match listing.directory() {
                    Some(listed) => listed.starts_with(folder),
                    None => of_mixed(listing, index),
                });
        listed_there || self.contains(folder)
    }

    /// 都列在哪几个目录里；混着好几个文件夹的列表没有一个目录，不算。
    pub(crate) fn listed_directories(&self) -> impl Iterator<Item = &Path> + '_ {
        self.listings
            .iter()
            .filter_map(DirectoryEntrySnapshot::directory)
    }

    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::with_capacity(self.len());
        paths.extend(self.entries().map(|entry| entry.path().to_path_buf()));
        paths
    }
}

/// 装着它的文件夹也在里面的去掉：文件夹整个搬走、删掉、压缩时，里面的已经跟着了，再单独做一遍不是找不到就是多一份。
/// 展开着的文件夹连同里面的一起选中、搜索结果里文件夹和里面的都中了，就会这样。
pub(crate) fn outermost_paths(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut folders: Vec<&Path> = paths.iter().filter_map(|path| path.parent()).collect();
    folders.dedup_by_key(|folder| folder.as_os_str());
    // 都在同一个文件夹里的，谁也不装着谁。
    if folders.len() < 2 {
        return paths;
    }
    let around: HashSet<&Path> = folders
        .iter()
        .flat_map(|folder| folder.ancestors())
        .collect();
    let chosen: HashSet<PathBuf> = paths
        .iter()
        .filter(|path| around.contains(path.as_path()))
        .cloned()
        .collect();
    paths.retain(|path| {
        !path
            .ancestors()
            .skip(1)
            .any(|around| chosen.contains(around))
    });
    paths
}

#[cfg(test)]
mod tests {
    use file_core::{EntryMetadata, FileKind};

    use super::*;

    /// 分栏里几栏都选着时，「用选中项新建文件夹」只收新文件夹旁边的。
    #[test]
    fn only_what_is_directly_in_the_folder_is_kept() {
        let listing = |folder: &str| {
            let entries = ["1", "2"].map(|name| {
                let path = Path::new(folder).join(name);
                DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
            });
            DirectoryEntrySnapshot::from(entries.to_vec())
        };
        let (outer, inner) = (listing("/a"), listing("/a/b"));
        let listed = [
            outer.clone().in_directory(Path::new("/a")),
            inner.clone().in_directory(Path::new("/a/b")),
        ];
        for [outer, inner] in [listed, [outer, inner]] {
            let mut targets = OperationTargets::all_of(&outer);
            targets.push(&inner, 0..2);

            let inside = targets.directly_in(Path::new("/a"));

            assert_eq!(inside.paths(), ["/a/1", "/a/2"].map(PathBuf::from));
        }
    }

    #[test]
    fn the_kept_ones_are_counted_in_the_order_shown() {
        let entries = [FileKind::Directory, FileKind::File, FileKind::File];
        let entries = entries.iter().zip(1..).map(|(kind, name)| {
            let path = PathBuf::from(format!("/a/{name}"));
            DirectoryEntry::new(path, *kind, EntryMetadata::default(), false)
        });
        let listing = DirectoryEntrySnapshot::from(entries.collect::<Vec<_>>());
        let mut targets = OperationTargets::all_of(&listing);
        targets.push(&listing, 0..2);

        let files = targets.only(|entry| entry.kind() == FileKind::File);

        let listed: Vec<_> = (0..files.len())
            .map(|index| files.get(index).expect("数得到的都有").path().to_owned())
            .collect();
        assert_eq!(listed, ["/a/2", "/a/3", "/a/2"].map(PathBuf::from));
        assert!(files.get(files.len()).is_none());
    }

    #[test]
    fn what_is_inside_a_chosen_folder_goes_with_it() {
        let outermost = |paths: &[&str]| {
            let paths = paths.iter().map(PathBuf::from).collect();
            outermost_paths(paths)
                .iter()
                .map(|path| path.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            outermost(&["/a/x", "/a/x/1", "/a/x/y/2", "/a/xy", "/b/z/3"]),
            ["/a/x", "/a/xy", "/b/z/3"]
        );
        // 搜索结果里谁先谁后不一定。
        assert_eq!(outermost(&["/a/x/1", "/a/x"]), ["/a/x"]);
        assert_eq!(outermost(&["/a/1", "/a/2"]), ["/a/1", "/a/2"]);
    }
}
