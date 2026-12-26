use std::os::unix::fs::symlink;

use file_core::EntryMetadata;

use super::*;

/// 一边的文件夹：放东西，照放的顺序列出来。
struct Side {
    folder: tempfile::TempDir,
    listed: Vec<DirectoryEntry>,
}

impl Side {
    fn new() -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
            listed: Vec::new(),
        }
    }

    fn list(&mut self, name: &str, kind: FileKind) -> PathBuf {
        let path = self.folder.path().join(name);
        let metadata = EntryMetadata::default();
        let entry = DirectoryEntry::new(path.clone(), kind, metadata, false);
        self.listed.push(entry);
        path
    }

    fn file(&mut self, name: &str, content: &str, seconds: u64) {
        let path = self.list(name, FileKind::File);
        fs::write(&path, content).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    fn folder(&mut self, name: &str) -> PathBuf {
        let path = self.list(name, FileKind::Directory);
        fs::create_dir(&path).unwrap();
        path
    }

    fn link(&mut self, name: &str, target: &str) {
        let path = self.list(name, FileKind::Symlink);
        symlink(target, path).unwrap();
    }

    fn names(&self, chosen: &[usize]) -> Vec<&str> {
        let name = |at: &usize| self.listed[*at].name().to_str().unwrap();
        chosen.iter().map(name).collect()
    }
}

#[test]
fn each_side_picks_what_only_it_has_or_has_newer() {
    let (mut first, mut second) = (Side::new(), Side::new());
    first.file("只有第一边有", "a", 100);
    second.file("只有第二边有", "a", 100);
    first.file("第一边新", "new", 200);
    second.file("第一边新", "old", 100);
    first.file("第二边新", "old", 100);
    second.file("第二边新", "new", 200);
    first.file("一样", "same", 100);
    second.file("一样", "same", 100);
    first.file("只差两秒", "same", 100);
    second.file("只差两秒", "same", 102);
    first.file("说不出谁新", "short", 100);
    second.file("说不出谁新", "much longer", 101);
    // 两边都有的文件夹不往里看。
    fs::write(first.folder("文件夹").join("里面多一个"), "a").unwrap();
    second.folder("文件夹");
    first.folder("只有第一边有的文件夹");
    first.file("一边是文件夹", "a", 100);
    second.folder("一边是文件夹");
    first.link("链接一样", "/there");
    second.link("链接一样", "/there");
    first.link("链接指的不一样", "/there");
    second.link("链接指的不一样", "/elsewhere");

    let found = compare_folders(&first.listed, &second.listed).unwrap();

    assert_eq!(
        first.names(&found.first),
        [
            "只有第一边有",
            "第一边新",
            "说不出谁新",
            "只有第一边有的文件夹",
            "一边是文件夹",
            "链接指的不一样",
        ]
    );
    assert_eq!(
        second.names(&found.second),
        [
            "只有第二边有",
            "第二边新",
            "说不出谁新",
            "一边是文件夹",
            "链接指的不一样",
        ]
    );
}

/// 有一个读不了，就不说「一样」也不说「不一样」。
#[test]
fn a_file_that_cannot_be_read_fails_the_comparison() {
    let (mut first, mut second) = (Side::new(), Side::new());
    first.file("报告", "a", 100);
    second.list("报告", FileKind::File);

    let failure = compare_folders(&first.listed, &second.listed).unwrap_err();

    assert!(failure.contains("报告"), "{failure}");
}
