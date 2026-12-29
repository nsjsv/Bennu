//! 随便种一棵树：怪名字、各种长度、链接、只读的、带标签的。做完一件事再逐项比：和种下去的一不一样。

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{symlink, FileExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Planted {
    pub kind: char,
    pub content: Vec<u8>,
    pub mode: u32,
    pub modified: (i64, i64),
    pub labels: BTreeMap<OsString, Vec<u8>>,
}

/// `directory` 里的每一样，按里面的路径。
pub fn grown(directory: &Path) -> BTreeMap<PathBuf, Planted> {
    let mut grown = BTreeMap::new();
    let mut waiting = vec![directory.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let metadata = path.symlink_metadata().unwrap();
            let (kind, content) = if metadata.is_symlink() {
                (
                    'l',
                    fs::read_link(&path).unwrap().into_os_string().into_vec(),
                )
            } else if metadata.is_dir() {
                waiting.push(path.clone());
                ('d', Vec::new())
            } else {
                ('f', fs::read(&path).unwrap())
            };
            let labels = xattr::list(&path)
                .unwrap()
                .filter(|name| name.as_bytes().starts_with(b"user."))
                .map(|name| {
                    let value = xattr::get(&path, &name).unwrap().unwrap();
                    (name, value)
                })
                .collect();
            let one = Planted {
                kind,
                content,
                mode: metadata.mode() & 0o7777,
                modified: (metadata.mtime(), metadata.mtime_nsec()),
                labels,
            };
            grown.insert(path.strip_prefix(directory).unwrap().to_path_buf(), one);
        }
    }
    grown
}

#[track_caller]
pub fn assert_same(
    planted: &BTreeMap<PathBuf, Planted>,
    out: &BTreeMap<PathBuf, Planted>,
    which: &str,
) {
    let wrong = planted
        .keys()
        .chain(out.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| planted.get(*path) != out.get(*path))
        .map(|path| {
            let brief = |tree: &BTreeMap<PathBuf, Planted>| {
                tree.get(path).map(|one| {
                    let start = String::from_utf8_lossy(&one.content[..one.content.len().min(40)])
                        .into_owned();
                    format!(
                        "{} {} {start:?} {:o} {:?} {:?}",
                        one.kind,
                        one.content.len(),
                        one.mode,
                        one.modified,
                        one.labels.keys()
                    )
                })
            };
            format!("{path:?}: {:?} → {:?}", brief(planted), brief(out))
        })
        .collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{which}\n{}", wrong.join("\n"));
}

pub struct Dice(u64);

impl Dice {
    /// 相邻的种子掷出来的也不相干。
    pub fn seeded(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % sides
    }

    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.roll(from.len())]
    }
}

const PIECES: [&str; 24] = [
    "a", "B", "report", "中文", "é", "e\u{301}", "😀", " ", ".", "..", "-", "@", "*", "?", "[x]",
    "\\", ":", "'", "\"", "$HOME", "%20", "&", ".txt", "\t",
];
const ODD_PIECES: [&[u8]; 3] = [b"\n", b"\xff", b"\xc4\xe3"];

pub fn any_name(dice: &mut Dice, odd: bool) -> OsString {
    loop {
        let mut name = Vec::new();
        for _ in 0..1 + dice.roll(4) {
            name.extend_from_slice(match odd && dice.roll(8) == 0 {
                true => dice.pick(&ODD_PIECES),
                false => dice.pick(&PIECES).as_bytes(),
            });
        }
        if name != b"." && name != b".." {
            return OsString::from_vec(name);
        }
    }
}

pub fn plant(dice: &mut Dice, directory: &Path, depth: usize, odd: bool) {
    for _ in 0..dice.roll(6) + usize::from(depth == 0) {
        let mut name = any_name(dice, odd);
        if dice.roll(20) == 0 {
            let mut longest = name.into_vec();
            longest.resize(255, b'n');
            name = OsString::from_vec(longest);
        }
        let path = directory.join(name);
        if path.symlink_metadata().is_err() {
            plant_one(dice, &path, depth, odd);
        }
    }
}

pub fn plant_one(dice: &mut Dice, path: &Path, depth: usize, odd: bool) {
    let modes = match dice.roll(6) {
        0 | 1 if depth < 3 => {
            fs::create_dir(path).unwrap();
            plant(dice, path, depth + 1, odd);
            [0o755, 0o700, 0o555]
        }
        2 => {
            let targets = [
                "a",
                "../a",
                "../..",
                "missing/中文",
                "/etc/hostname",
                "/",
                ".",
            ];
            return symlink(dice.pick(&targets), path).unwrap();
        }
        _ => {
            let size = dice.pick(&[0, 1, 511, 512, 513, 70_000]);
            let bytes: Vec<u8> = (0..size).map(|_| dice.roll(251) as u8).collect();
            fs::write(path, bytes).unwrap();
            // 跳着写、后面留空的：没写过的地方是空洞。
            if dice.roll(4) == 0 {
                let file = fs::OpenOptions::new().write(true).open(path).unwrap();
                file.set_len(dice.roll(60) as u64 * 10_000).unwrap();
                for _ in 0..dice.roll(3) {
                    let at = dice.roll(60) as u64 * 10_000;
                    file.write_all_at(b"written later", at).unwrap();
                }
            }
            [0o644, 0o755, 0o444]
        }
    };
    for (name, value) in [
        ("user.xdg.tags", "工作,b".as_bytes()),
        ("user.binary", b"\0\xff"),
    ] {
        if dice.roll(4) == 0 {
            xattr::set(path, name, value).unwrap();
        }
    }
    let seconds = dice.pick(&[315_619_200, 1_000_000_001, 1_700_000_003, 2_100_000_000]);
    let time = UNIX_EPOCH + Duration::new(seconds, 123_456_789);
    fs::File::open(path).unwrap().set_modified(time).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(dice.pick(&modes))).unwrap();
}

/// 只读的文件夹里删不了东西，临时目录就收不走。
pub fn make_removable(directory: &Path) {
    let mode = fs::metadata(directory).unwrap().mode() & 0o7777;
    fs::set_permissions(directory, fs::Permissions::from_mode(mode | 0o700)).unwrap();
    for entry in fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            make_removable(&entry.path());
        }
    }
}
