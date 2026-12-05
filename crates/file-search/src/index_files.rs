//! 索引库由哪几个文件组成。服务打开、隔离坏库和界面关掉索引时删库都按这一份，不各写一套。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::error::{SearchError, SearchResult};

const DATABASE_FILE_NAME: &str = "search.sqlite";

/// 索引库在应用数据目录里的位置。
pub fn search_index_database_in(data_directory: &Path) -> PathBuf {
    data_directory.join(DATABASE_FILE_NAME)
}

/// 主库和 SQLite 的两个旁路文件（WAL、共享内存），主库在前。
pub fn search_index_files(database_path: &Path) -> [PathBuf; 3] {
    [
        database_path.to_path_buf(),
        sidecar_path(database_path, "-wal"),
        sidecar_path(database_path, "-shm"),
    ]
}

/// 存在的那几个，都得是普通文件：链接或别的类型报错，免得顺着链接动到库外的东西。
pub fn existing_search_index_files(database_path: &Path) -> SearchResult<Vec<PathBuf>> {
    let mut existing_paths = Vec::new();
    for path in search_index_files(database_path) {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_file() => existing_paths.push(path),
            Ok(_) => return Err(SearchError::InvalidManagedIndexMember { path }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(SearchError::Io { path, source }),
        }
    }
    Ok(existing_paths)
}

/// 删掉索引库。只在服务已经停了的时候调：服务还开着库时删掉，它会接着往已经没有名字的文件里写。
/// 先查完全部成员再删，有一个不是普通文件就一个都不删。
pub fn remove_search_index(database_path: &Path) -> SearchResult<()> {
    for path in existing_search_index_files(database_path)? {
        fs::remove_file(&path).map_err(|source| SearchError::Io { path, source })?;
    }
    Ok(())
}

fn sidecar_path(database_path: &Path, suffix: &str) -> PathBuf {
    let mut sidecar = database_path.as_os_str().to_os_string();
    sidecar.push(suffix);
    PathBuf::from(sidecar)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use tempfile::tempdir;

    use super::*;

    #[test]
    fn remove_search_index_deletes_the_database_and_its_sidecars_only() {
        let directory = tempdir().unwrap();
        let database_path = search_index_database_in(directory.path());
        for path in search_index_files(&database_path) {
            fs::write(path, b"index").unwrap();
        }
        let neighbour = directory.path().join("state.sqlite");
        fs::write(&neighbour, b"state").unwrap();

        remove_search_index(&database_path).unwrap();

        for path in search_index_files(&database_path) {
            assert!(!path.exists(), "{path:?} should be removed");
        }
        assert!(neighbour.exists());
        remove_search_index(&database_path).unwrap();
    }

    #[test]
    fn remove_search_index_refuses_a_link_without_touching_anything() {
        let directory = tempdir().unwrap();
        let database_path = search_index_database_in(directory.path());
        fs::write(&database_path, b"index").unwrap();
        let target = directory.path().join("elsewhere");
        fs::write(&target, b"not the index").unwrap();
        let [_, wal, _] = search_index_files(&database_path);
        symlink(&target, &wal).unwrap();

        let error = remove_search_index(&database_path).unwrap_err();

        assert!(matches!(error, SearchError::InvalidManagedIndexMember { path } if path == wal));
        assert!(database_path.exists());
        assert!(wal.symlink_metadata().is_ok());
        assert_eq!(fs::read(&target).unwrap(), b"not the index");
    }
}
