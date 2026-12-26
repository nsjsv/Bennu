use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// 一批路径，按所在的文件夹分开：问一个路径在不在里面、它的上级在不在里面，和这批有多少个无关。几万个的在后台建。
#[derive(Debug, Clone, Default)]
pub(crate) struct PathBatch {
    folders: HashMap<PathBuf, HashSet<OsString>>,
}

/// 路径的（上级目录, 名字）；根目录没有上级，记在空路径下。
pub(crate) fn folder_and_name(path: &Path) -> (&Path, &OsStr) {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => (parent, name),
        _ => (Path::new(""), path.as_os_str()),
    }
}

impl PathBatch {
    pub(crate) fn contains(&self, path: &Path) -> bool {
        let (folder, name) = folder_and_name(path);
        self.folders
            .get(folder)
            .is_some_and(|names| names.contains(name))
    }

    /// `path` 自己或者它的哪一级上级在里面。
    pub(crate) fn covers(&self, path: &Path) -> bool {
        path.ancestors().any(|around| self.contains(around))
    }

    /// 每个文件夹里有哪些名字。
    pub(crate) fn folders(&self) -> impl Iterator<Item = (&Path, &HashSet<OsString>)> {
        self.folders
            .iter()
            .map(|(folder, names)| (folder.as_path(), names))
    }
}

impl<P: AsRef<Path>> FromIterator<P> for PathBatch {
    fn from_iter<I: IntoIterator<Item = P>>(paths: I) -> Self {
        let mut batch = Self::default();
        for path in paths {
            let (folder, name) = folder_and_name(path.as_ref());
            // 一批里多半在同一个文件夹：有了就不再复制一遍文件夹的路径。
            match batch.folders.get_mut(folder) {
                Some(names) => {
                    names.insert(name.to_os_string());
                }
                None => {
                    let names = HashSet::from([name.to_os_string()]);
                    batch.folders.insert(folder.to_path_buf(), names);
                }
            }
        }
        batch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_knows_its_paths_and_everything_inside_them() {
        let batch = PathBatch::from_iter(["/a/x", "/a/y", "/b/z", "/"]);
        assert!(batch.contains(Path::new("/a/x")) && batch.contains(Path::new("/")));
        assert!(!batch.contains(Path::new("/a")) && !batch.contains(Path::new("/a/x/in")));

        let batch = PathBatch::from_iter(["/a/x", "/b/z"]);
        assert!(batch.covers(Path::new("/a/x")) && batch.covers(Path::new("/a/x/deep/in")));
        assert!(!batch.covers(Path::new("/a")) && !batch.covers(Path::new("/a/xy")));
        assert_eq!(batch.folders().count(), 2);
    }
}
