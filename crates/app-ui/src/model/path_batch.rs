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

    /// `paths` 里第一个没有被 [`Self::covers`] 的。挨着的多半在同一个文件夹，换了文件夹才从头往上问一遍：几万个都在
    /// 里面时，一个只查一次名字。
    pub(crate) fn first_outside<'p>(
        &self,
        paths: impl IntoIterator<Item = &'p Path>,
    ) -> Option<&'p Path> {
        let mut folder: Option<(&Path, bool, Option<&HashSet<OsString>>)> = None;
        paths.into_iter().find(|path| {
            let (parent, name) = folder_and_name(path);
            let (_, covered, names) = match folder {
                Some(known) if known.0.as_os_str() == parent.as_os_str() => known,
                _ => *folder.insert((parent, self.covers(parent), self.folders.get(parent))),
            };
            !covered && !names.is_some_and(|names| names.contains(name))
        })
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.folders()
            .flat_map(|(folder, names)| names.iter().map(|name| folder.join(name)))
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

    #[test]
    fn the_first_path_outside_is_the_first_one_not_covered() {
        let batch = PathBatch::from_iter(["/a/x", "/a/y", "/b"]);
        let paths = [
            "/a/x",
            "/a/y",
            "/a/x/in",
            "/b/in",
            "/b/deep/in",
            "/b",
            "/a/z",
            "/c",
        ]
        .map(Path::new);
        for start in 0..paths.len() {
            let expected = paths[start..].iter().find(|path| !batch.covers(path));
            let found = batch.first_outside(paths[start..].iter().copied());
            assert_eq!(found, expected.copied());
        }
        assert_eq!(batch.first_outside(paths[..6].iter().copied()), None);
    }
}
