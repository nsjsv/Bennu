//! 别的程序乱改搜索位置里的东西：写、改名、换成别的种类、整个文件夹挪走、收回权限，服务也不时关掉再开。停下来以后，
//! 索引里有的和盘上的一样，搜正文找到的就是现在写着它的那几个。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::Connection;

use crate::database::SearchDatabase;
use crate::model::SearchQuery;
use crate::query_state::QueryState;
use crate::SearchIndexConfig;

use super::tests::search_path_file_beside;
use super::SearchDaemonCore;

/// 一直在改的路径最多退避一分钟，再加上等它安静；正文冷却另有十五秒。
const LONGEST_WAIT: Duration = Duration::from_secs(100);

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % sides
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.roll(from.len())]
    }
}

/// 路径 → 种类、大小、写着的那个字（文件夹没有）。
type Entries = BTreeMap<PathBuf, (&'static str, u64, String)>;

fn on_disk(directory: &Path, entries: &mut Entries) {
    let Ok(listing) = fs::read_dir(directory) else {
        return;
    };
    for entry in listing {
        let entry = entry.unwrap();
        let metadata = entry.metadata().unwrap();
        if metadata.is_dir() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            entries.insert(entry.path(), ("directory", 0, String::new()));
            on_disk(&entry.path(), entries);
        } else {
            let written = fs::read_to_string(entry.path()).unwrap_or_default();
            entries.insert(entry.path(), ("file", metadata.len(), written));
        }
    }
}

fn indexed(database_path: &Path) -> BTreeMap<PathBuf, (String, u64)> {
    let connection = Connection::open(database_path).unwrap();
    let mut rows = connection
        .prepare("SELECT path, kind, size FROM files WHERE observation_state = 'observable'")
        .unwrap();
    let rows = rows.query_map([], |row| {
        let path = PathBuf::from(std::ffi::OsString::from_vec(row.get(0)?));
        Ok((path, (row.get(1)?, row.get::<_, i64>(2)? as u64)))
    });
    rows.unwrap().map(Result::unwrap).collect()
}

fn containing(database: &SearchDatabase, word: &str) -> BTreeSet<PathBuf> {
    let mut query = SearchQuery::global(1, word);
    query.limit = 200;
    let found = database.search(&query, &QueryState::default()).unwrap();
    found.hits.into_iter().map(|hit| hit.path).collect()
}

/// 索引和盘上哪里不一样；一样就是空的。
fn differences(home: &Path, database_path: &Path, words: &[String]) -> Vec<String> {
    let mut disk = Entries::new();
    on_disk(home, &mut disk);
    let indexed = indexed(database_path);
    let mut wrong = Vec::new();
    for (path, (kind, size, _)) in &disk {
        match indexed.get(path) {
            None => wrong.push(format!("少了 {path:?}")),
            Some((indexed_kind, _)) if indexed_kind != kind => {
                wrong.push(format!("{path:?} 是 {kind}，记成 {indexed_kind}"));
            }
            Some((_, indexed_size)) if *kind == "file" && indexed_size != size => {
                wrong.push(format!("{path:?} 有 {size}，记成 {indexed_size}"));
            }
            Some(_) => {}
        }
    }
    let stale = indexed
        .keys()
        .filter(|path| !disk.contains_key(*path) && *path != home);
    wrong.extend(stale.map(|path| format!("多了 {path:?}")));
    let database = SearchDatabase::open_read_only(database_path).unwrap();
    for word in words {
        let written = disk.iter().filter(|(_, (_, _, text))| text.contains(word));
        let written: BTreeSet<_> = written.map(|(path, _)| path.clone()).collect();
        let found = containing(&database, word);
        if found != written {
            wrong.push(format!("{word} 写在 {written:?}，搜到 {found:?}"));
        }
    }
    wrong
}

fn change(dice: &mut Dice, folders: &[PathBuf], words: &mut Vec<String>) -> String {
    let names = ["a.txt", "b.txt", "c.txt", "sub", "资料", ".hide", "d.md"];
    let path = |dice: &mut Dice| dice.pick(folders).join(dice.pick(&names));
    // 每次写的长短都不一样：大小和修改时间都和原来一样的，当成内容没变（只改了标签、权限的不用重读）。
    let mut written = || {
        let word = format!("w{}q{}", words.len(), std::process::id());
        let text = word.clone() + &"\n".repeat(words.len());
        words.push(word);
        text
    };
    let target = path(dice);
    match dice.roll(11) {
        0..=2 => {
            let done = fs::write(&target, written()).is_ok();
            format!("写 {target:?} {done}")
        }
        3 | 4 => {
            let done = fs::create_dir(&target).is_ok();
            format!("建文件夹 {target:?} {done}")
        }
        5 => {
            let done = fs::remove_file(&target).is_ok();
            format!("删 {target:?} {done}")
        }
        6 => {
            let done = fs::remove_dir_all(&target).is_ok();
            format!("删文件夹 {target:?} {done}")
        }
        7 | 8 => {
            let from = path(dice);
            let done = fs::rename(&from, &target).is_ok();
            format!("改名 {from:?} → {target:?} {done}")
        }
        9 => {
            let part = target.with_file_name(".part");
            let done = fs::write(&part, written()).is_ok() && fs::rename(&part, &target).is_ok();
            let _ = fs::remove_file(&part);
            format!("先写临时名再换成 {target:?} {done}")
        }
        _ => {
            let folder = dice.pick(folders);
            let mode = *dice.pick(&[0o000, 0o755]);
            let done = fs::set_permissions(folder, fs::Permissions::from_mode(mode)).is_ok();
            format!("权限 {folder:?} {mode:o} {done}")
        }
    }
}

/// 读不了的先藏着，放开了才比得出来。整棵都看：收了权限又改了名的，按原来的名字找不到。
fn open_up(folder: &Path) {
    fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).unwrap();
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            open_up(&entry.path());
        }
    }
}

fn play(seed: u64, rounds: usize) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let workspace = tempfile::tempdir().unwrap();
    let home = workspace.path().canonicalize().unwrap().join("home");
    let folders = ["", "sub", "sub/sub", "资料", "资料/sub"].map(|inside| home.join(inside));
    for folder in &folders {
        fs::create_dir_all(folder).unwrap();
    }
    let database_path = workspace.path().join("search.sqlite");
    let serve = || {
        let core = SearchDaemonCore::new(
            database_path.clone(),
            search_path_file_beside(&database_path),
            SearchIndexConfig {
                roots: vec![home.clone()],
                ..SearchIndexConfig::default()
            },
        )
        .unwrap();
        core.start_index_maintenance().unwrap();
        core
    };
    let mut service = Some(serve());
    let (mut did, mut words) = (Vec::new(), Vec::new());
    for round in 1..=rounds {
        for _ in 0..1 + dice.roll(40) {
            did.push(match (dice.roll(20), service.take()) {
                (0, Some(running)) => {
                    running.shutdown().unwrap();
                    "——服务关了".to_owned()
                }
                (0, None) => {
                    service = Some(serve());
                    "——服务开了".to_owned()
                }
                (_, running) => {
                    service = running;
                    change(&mut dice, &folders, &mut words)
                }
            });
            thread::sleep(Duration::from_millis([0, 0, 30, 400, 2500][dice.roll(5)]));
        }
        service.get_or_insert_with(serve);
        open_up(&home);
        did.push("——停下来".to_owned());
        let stopped = Instant::now();
        loop {
            let wrong = differences(&home, &database_path, &words);
            if wrong.is_empty() {
                break;
            }
            assert!(
                stopped.elapsed() < LONGEST_WAIT,
                "CHANGED_BY_OTHERS_SEED={seed} 第 {round} 轮\n{}\n{}",
                did[did.len().saturating_sub(40)..].join("\n"),
                wrong.join("\n"),
            );
            thread::sleep(Duration::from_millis(250));
        }
        let mut disk = Entries::new();
        on_disk(&home, &mut disk);
        let waited = stopped.elapsed().as_secs();
        println!(
            "种子 {seed} 第 {round} 轮：{} 项，{waited} 秒对上",
            disk.len()
        );
    }
    service.expect("停下来时开着").shutdown().unwrap();
}

/// 要等安静、退避和冷却，一组几分钟，平时不跑。`CHANGED_BY_OTHERS_SECONDS=600` 连着过这么久，
/// `CHANGED_BY_OTHERS_SEED` 从第几组起。
#[test]
#[ignore = "一组几分钟"]
fn the_index_matches_the_disk_after_other_programs_change_it() {
    let asked = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|given| given.parse().expect("整数"))
    };
    let lasting = Duration::from_secs(asked("CHANGED_BY_OTHERS_SECONDS").unwrap_or(0));
    let mut seed: u64 = asked("CHANGED_BY_OTHERS_SEED").unwrap_or(1);
    let started = Instant::now();
    loop {
        play(seed, 3);
        seed += 1;
        if started.elapsed() >= lasting {
            return;
        }
    }
}
