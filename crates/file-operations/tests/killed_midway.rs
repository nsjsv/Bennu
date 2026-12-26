//! 反复造一堆文件，让另一个进程复制、移动、替换、合并、批量改名、压缩、放回收站，随机的时刻把它杀掉（取消掉），再逐个
//! 核对：一个文件都没丢，正式名字下面没有半截的，照样再做一次能做完。
//!
//! 默认不跑：`FILE_MANAGER_KILL_FOLDERS=<文件夹>[:<另一块盘上的文件夹>] FILE_MANAGER_KILL_SECONDS=60 cargo test -p
//! file-operations --test killed_midway nothing_is_lost -- --ignored --nocapture`。给两块盘就在两块盘之间搬。出错时
//! 说出种子，`FILE_MANAGER_KILL_SEED=<种子>` 从那一次开始。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use file_core::{
    ArchiveCompressionLevel, ArchiveCreationRequest, ArchiveExtractionPlacement,
    ArchiveExtractionRequest, ArchiveFormat, BatchRenameItem, TransferConflictStrategy,
};
use file_operations::{
    run_file_operation, FileOperationCompletion, FileOperationQueue, QueuedFileOperation,
    QueuedTransfer,
};

const PLAN: &str = "FILE_MANAGER_KILL_PLAN";

/// 每个种子一串固定的数：子进程照种子算得出同一件活，出错时能重来。
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % sides
    }
}

/// 自己说得出自己是谁、多长的内容：在哪都认得出它，也看得出全不全。
fn content(id: u64, length: usize) -> Vec<u8> {
    let mut bytes = [id, length as u64].map(u64::to_le_bytes).concat();
    let mut state = id.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    while bytes.len() < length {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(id);
        bytes.extend_from_slice(&(state >> 7).to_le_bytes());
    }
    bytes.truncate(length);
    bytes
}

const SHORTEST: usize = 16;

/// 完整的内容是哪一个；半截的、串了的是 `None`。
fn whole(bytes: &[u8]) -> Option<u64> {
    let word = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    let (id, length) = (word(0)?, word(8)? as usize);
    (bytes.len() == length && content(id, length) == bytes).then_some(id)
}

/// 一次要做的活和动手前的样子。
struct Plan {
    kind: Kind,
    operation: QueuedFileOperation,
    names: Vec<&'static str>,
    strategies: Vec<TransferConflictStrategy>,
    src: PathBuf,
    dst: PathBuf,
    /// 要搬、要拷的。
    sources: BTreeSet<u64>,
    /// 目标里原来的，不管停在哪一步都得在。
    kept: BTreeSet<u64>,
    /// 目标里原来的、要换掉的：换它的那些全到了位置上，才能没了。
    replaced: BTreeMap<u64, (PathBuf, BTreeSet<u64>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Copy,
    Move,
    Rename,
    Compress,
    Trash,
}

impl Plan {
    /// 上次停在一半，用户照样再做一次：剩下的接着来，已经到了的文件夹并进去、文件换掉。
    fn again(&self) -> Option<QueuedFileOperation> {
        let left = self.names.iter().zip(&self.strategies);
        let left = left.filter(|(name, _)| self.src.join(name).exists());
        let transfers: Vec<_> = left
            .map(|(name, strategy)| QueuedTransfer {
                source: self.src.join(name),
                target: self.dst.join(name),
                conflict_strategy: match strategy {
                    TransferConflictStrategy::Fail if self.src.join(name).is_dir() => {
                        TransferConflictStrategy::Merge
                    }
                    TransferConflictStrategy::Fail => TransferConflictStrategy::Replace,
                    other => *other,
                },
            })
            .collect();
        match self.kind {
            _ if transfers.is_empty() => None,
            Kind::Copy => Some(QueuedFileOperation::Copy { transfers }),
            Kind::Move => Some(QueuedFileOperation::Move { transfers }),
            Kind::Rename | Kind::Compress | Kind::Trash => None,
        }
    }
}

/// 往 `path` 放一个文件或者一个文件夹，记下放了哪些内容。
fn plant(dice: &mut Dice, path: &Path, next: &mut u64, planted: &mut BTreeSet<u64>) {
    let file = |dice: &mut Dice, path: &Path, next: &mut u64, planted: &mut BTreeSet<u64>| {
        let length = match dice.roll(10) {
            0 => 1 << (20 + dice.roll(3)),
            1..=3 => 20_000 + dice.roll(200_000) as usize,
            _ => SHORTEST + dice.roll(5_000) as usize,
        };
        *next += 1;
        planted.insert(*next);
        fs::write(path, content(*next, length)).unwrap();
    };
    if dice.roll(3) > 0 {
        return file(dice, path, next, planted);
    }
    fs::create_dir(path).unwrap();
    for index in 0..dice.roll(12) {
        let inner = path.join(format!("里面 {index}.bin"));
        if dice.roll(5) == 0 {
            fs::create_dir(&inner).unwrap();
            for index in 0..dice.roll(4) {
                file(dice, &inner.join(format!("{index}")), next, planted);
            }
        } else {
            file(dice, &inner, next, planted);
        }
    }
}

const NAMES: [&str; 7] = [
    "照片.jpg",
    "album",
    "a b.txt",
    ".隐藏的",
    "x.tar.gz",
    "-rf",
    "报告 (1).docx",
];

/// 照种子定一件活。头一次叫（父进程）时把文件放好，子进程再叫只算出同一件活。
fn plan(seed: u64, from: &Path, to: &Path) -> Plan {
    let mut dice = Dice(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
    for _ in 0..8 {
        dice.roll(2);
    }
    let (src, dst) = (from.join("src"), to.join("dst"));
    let names = NAMES[..1 + dice.roll(NAMES.len() as u64) as usize].to_vec();
    let kind = match dice.roll(8) {
        0 | 1 => Kind::Copy,
        2..=4 => Kind::Move,
        5 => Kind::Rename,
        6 => Kind::Compress,
        _ => Kind::Trash,
    };
    let strategies: Vec<_> = names
        .iter()
        .map(|_| match dice.roll(5) {
            0 | 1 => TransferConflictStrategy::Fail,
            2 => TransferConflictStrategy::Replace,
            3 => TransferConflictStrategy::Merge,
            _ => TransferConflictStrategy::KeepBoth,
        })
        .collect();
    let (mut sources, mut kept) = (BTreeSet::new(), BTreeSet::new());
    let mut replaced = BTreeMap::new();
    if !src.exists() {
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        let mut next = seed << 16;
        for (name, strategy) in names.iter().zip(&strategies) {
            let (mut new, mut old) = (BTreeSet::new(), BTreeSet::new());
            plant(&mut dice, &src.join(name), &mut next, &mut new);
            if *strategy != TransferConflictStrategy::Fail {
                plant(&mut dice, &dst.join(name), &mut next, &mut old);
            }
            let transferring = matches!(kind, Kind::Copy | Kind::Move);
            match transferring && *strategy == TransferConflictStrategy::Replace {
                true => replaced.extend(
                    old.into_iter()
                        .map(|id| (id, (dst.join(name), new.clone()))),
                ),
                false => kept.extend(old),
            }
            sources.extend(new);
        }
    }
    let transfers = || {
        let each = names.iter().zip(&strategies);
        each.map(|(name, strategy)| QueuedTransfer {
            source: src.join(name),
            target: dst.join(name),
            conflict_strategy: *strategy,
        })
        .collect()
    };
    let paths = || names.iter().map(|name| src.join(name));
    let operation = match kind {
        Kind::Copy => QueuedFileOperation::Copy {
            transfers: transfers(),
        },
        Kind::Move => QueuedFileOperation::Move {
            transfers: transfers(),
        },
        // 前一个改成后一个的名字，最后一个绕回头一个。
        Kind::Rename => QueuedFileOperation::BatchRename {
            items: (0..names.len())
                .map(|index| BatchRenameItem {
                    from: src.join(names[index]),
                    to: src.join(names[(index + 1) % names.len()]),
                })
                .filter(|item| item.from != item.to)
                .collect(),
        },
        Kind::Compress => {
            let format = [
                ArchiveFormat::Zip,
                ArchiveFormat::TarZst,
                ArchiveFormat::TarGz,
            ][Dice(seed.wrapping_mul(7919) | 1).roll(3) as usize];
            QueuedFileOperation::CreateArchive {
                request: ArchiveCreationRequest {
                    sources: paths().collect(),
                    target: packed(&dst, format),
                    format,
                    compression_level: ArchiveCompressionLevel::Fast,
                    password: None,
                    volume_size: None,
                },
            }
        }
        Kind::Trash => QueuedFileOperation::Trash {
            paths: paths().collect(),
        },
    };
    Plan {
        kind,
        operation,
        names,
        strategies,
        src,
        dst,
        sources,
        kept,
        replaced,
    }
}

fn packed(folder: &Path, format: ArchiveFormat) -> PathBuf {
    folder.join(format!("包.{}", format.extension()))
}

/// 隐藏的过渡名字（没换成正式名的、换下来的、搬走了正在删的、改名绕圈的），和它们里面的。
fn is_provisional(path: &Path, root: &Path) -> bool {
    let marks = [".part", ".replaced", ".moved", ".bennu-"];
    let relative = path.strip_prefix(root).unwrap();
    relative.iter().any(|name| {
        let name = name.to_string_lossy();
        name.starts_with('.') && marks.iter().any(|mark| name.contains(mark))
    })
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => folders.push(path),
                false => files.push(path),
            }
        }
    }
    files
}

/// 每个内容完整的都在哪；正式名字下面有半截的就报错。
fn whole_files(roots: &[PathBuf]) -> Result<BTreeMap<u64, Vec<PathBuf>>, String> {
    let mut found: BTreeMap<u64, Vec<PathBuf>> = BTreeMap::new();
    for root in roots {
        for path in files_under(root) {
            let name = path.file_name().unwrap().to_string_lossy();
            if name.ends_with(".trashinfo") || name.starts_with("包") {
                continue;
            }
            match whole(&fs::read(&path).unwrap()) {
                Some(id) => found.entry(id).or_default().push(path),
                None if is_provisional(&path, root) => {}
                None => return Err(format!("正式名字下面是半截的：{}", path.display())),
            }
        }
    }
    Ok(found)
}

/// 停在这一步时该守住的都守住了没有。
fn check(plan: &Plan, roots: &[PathBuf]) -> Result<(), String> {
    let found = whole_files(roots)?;
    let places = |id: &u64| found.get(id).map(Vec::as_slice).unwrap_or_default();
    let settled = |path: &PathBuf| {
        let root = roots.iter().find(|root| path.starts_with(root)).unwrap();
        !is_provisional(path, root)
    };
    for id in &plan.sources {
        let safe = places(id).iter().any(|path| match plan.kind {
            // 拷、压缩不动源。
            Kind::Copy | Kind::Compress => path.starts_with(&plan.src),
            Kind::Move | Kind::Trash => settled(path),
            // 绕成一圈的过一下临时名，临时名带着原名。
            Kind::Rename => true,
        });
        if !safe {
            return Err(format!("第 {id} 个丢了，只在：{:?}", places(id)));
        }
    }
    if let Some(lost) = plan.kept.iter().find(|id| !places(id).iter().any(settled)) {
        return Err(format!("目标里原来的第 {lost} 个丢了：{:?}", places(lost)));
    }
    for (id, (place, by)) in &plan.replaced {
        let arrived = |id| places(id).iter().any(|path| path.starts_with(place));
        if places(id).is_empty() && !by.iter().all(arrived) {
            return Err(format!(
                "旧的第 {id} 个没了，换它的还没全到 {}",
                place.display()
            ));
        }
    }
    check_archive(plan, &roots[0])
}

/// 正式名字的压缩包解得开、一个不少。
fn check_archive(plan: &Plan, scratch: &Path) -> Result<(), String> {
    let QueuedFileOperation::CreateArchive { request } = &plan.operation else {
        return Ok(());
    };
    if !request.target.exists() {
        return Ok(());
    }
    let out = scratch.join("解出来");
    fs::create_dir(&out).unwrap();
    let request = ArchiveExtractionRequest::into_directory(
        request.target.clone(),
        &out,
        ArchiveExtractionPlacement::Smart,
    )
    .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let extract = QueuedFileOperation::ExtractArchive { request };
    let extracted = runtime.block_on(carry_out(extract, None));
    let inside = whole_files(std::slice::from_ref(&out))?;
    match plan.sources.iter().find(|id| !inside.contains_key(id)) {
        Some(lost) => Err(format!("压缩包里少了第 {lost} 个：{extracted:?}")),
        None => Ok(()),
    }
}

async fn carry_out(
    operation: QueuedFileOperation,
    cancel: Option<Duration>,
) -> FileOperationCompletion {
    let mut queue = FileOperationQueue::new();
    let id = queue.enqueue(operation);
    let running = queue.poll_driver_launch().unwrap();
    let (events, mut received) = tokio::sync::mpsc::channel(64);
    let drain = tokio::spawn(async move { while received.recv().await.is_some() {} });
    let run = tokio::spawn(run_file_operation(running, events));
    if let Some(after) = cancel {
        tokio::time::sleep(after).await;
        queue.cancel(id);
    }
    let completion = run.await.unwrap();
    drain.await.unwrap();
    completion
}

/// 子进程：照种子做那件活。父进程在标准输入上说开始。
#[test]
#[ignore = "killed_midway 自己起的子进程"]
fn carry_out_one_plan() {
    let Ok(order) = std::env::var(PLAN) else {
        return;
    };
    let mut parts = order.split('\n');
    let mut next = || parts.next().unwrap();
    let seed = next().parse().unwrap();
    let (from, to) = (PathBuf::from(next()), PathBuf::from(next()));
    let cancel = next().parse().ok().map(Duration::from_micros);
    let again = next() == "again";
    let plan = plan(seed, &from, &to);
    let operation = match again {
        true => plan.again(),
        false => Some(plan.operation),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    println!("\n准备好了");
    std::io::stdin().read_exact(&mut [0]).unwrap();
    if let Some(operation) = operation {
        println!("{:?}", runtime.block_on(carry_out(operation, cancel)));
    }
    println!("做完了");
}

enum Stop {
    Kill(Duration),
    Cancel(Duration),
    Never,
}

/// 起子进程做一遍，到时候停掉。返回它说的话。
fn run_child(seed: u64, from: &Path, to: &Path, stop: &Stop, again: bool) -> String {
    let cancel = match stop {
        Stop::Cancel(after) => after.as_micros().to_string(),
        Stop::Kill(_) | Stop::Never => String::new(),
    };
    let order = [
        seed.to_string(),
        from.display().to_string(),
        to.display().to_string(),
        cancel,
        if again { "again" } else { "first" }.to_owned(),
    ];
    let home = from.join("home");
    fs::create_dir_all(&home).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "carry_out_one_plan", "--ignored", "--nocapture"])
        .env(PLAN, order.join("\n"))
        .env("HOME", &home)
        .env_remove("XDG_DATA_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while line != "准备好了\n" {
        line.clear();
        assert_ne!(said.read_line(&mut line).unwrap(), 0, "子进程没起来");
    }
    child.stdin.take().unwrap().write_all(b"!").unwrap();
    if let Stop::Kill(after) = stop {
        std::thread::sleep(*after);
        child.kill().unwrap();
    }
    let mut rest = Vec::new();
    said.read_to_end(&mut rest).unwrap();
    child.wait().unwrap();
    String::from_utf8_lossy(&rest).into_owned()
}

#[test]
#[ignore = "要几分钟到几小时，见文件开头"]
fn nothing_is_lost_when_killed_at_any_moment() {
    let folders = std::env::var_os("FILE_MANAGER_KILL_FOLDERS").expect("在哪造文件");
    let folders: Vec<_> = std::env::split_paths(&folders).collect();
    let number = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|text| text.parse::<u64>().unwrap())
    };
    let time = Duration::from_secs(number("FILE_MANAGER_KILL_SECONDS").unwrap_or(60));
    let first = number("FILE_MANAGER_KILL_SEED").unwrap_or(1);
    let started = Instant::now();
    let mut tally: BTreeMap<(Kind, &str), u64> = BTreeMap::new();
    for seed in first.. {
        if started.elapsed() > time {
            break;
        }
        let from = tempfile::tempdir_in(&folders[0]).unwrap();
        let to = tempfile::tempdir_in(folders.last().unwrap()).unwrap();
        let plan = plan(seed, from.path(), to.path());
        let mut dice = Dice(seed.wrapping_mul(104_729) | 1);
        // 早的多、晚的少：小的活几百微秒就做完了。
        let after = Duration::from_micros((50 << dice.roll(12)) + dice.roll(400));
        let (how, stop) = match dice.roll(5) {
            0 => ("做完", Stop::Never),
            1 => ("取消", Stop::Cancel(after)),
            _ => ("杀掉", Stop::Kill(after)),
        };
        let said = run_child(seed, from.path(), to.path(), &stop, false);
        let finished = said.contains("做完了");
        let how = match (how, finished) {
            ("杀掉", true) => "没来得及杀",
            (how, _) => how,
        };
        *tally.entry((plan.kind, how)).or_default() += 1;
        let roots = [from.path().to_path_buf(), to.path().to_path_buf()];
        let verdict = check(&plan, &roots).and_then(|()| {
            if finished {
                check_leftovers(&roots, how != "取消")?;
            }
            // 停在一半的照样再做一次：做得完，还是一个不少。
            if finished || plan.again().is_none() {
                return Ok(());
            }
            let before = whole_files(&roots)?;
            let said = run_child(seed, from.path(), to.path(), &Stop::Never, true);
            match said.contains("Succeeded") {
                true => check_again(&plan, &roots, &before),
                false => Err(format!("再做一次没做成：{said}")),
            }
        });
        if let Err(problem) = verdict {
            let (from, to) = (from.keep(), to.keep());
            panic!(
                "种子 {seed}，{:?}，{how}（{after:?}）：{problem}\n留在 {} 和 {}\n{said}",
                plan.kind,
                from.display(),
                to.display()
            );
        }
    }
    println!("{tally:#?}");
}

/// 照样再做一次、做完了以后：都在该在的地方。
fn check_again(
    plan: &Plan,
    roots: &[PathBuf],
    before: &BTreeMap<u64, Vec<PathBuf>>,
) -> Result<(), String> {
    let found = whole_files(roots)?;
    let mut wanted = plan.sources.union(&plan.kept);
    match wanted.find(|id| !found.contains_key(id)) {
        Some(lost) => Err(format!(
            "再做一次以后第 {lost} 个没了，之前在 {:?}；{:?}",
            before.get(lost),
            plan.names.iter().zip(&plan.strategies).collect::<Vec<_>>()
        )),
        None => Ok(()),
    }
}

/// 做完了什么都不剩；取消了没写完的文件不剩，旧的也放回去了（没做完的文件夹 `.part` 留着）。
fn check_leftovers(roots: &[PathBuf], completed: bool) -> Result<(), String> {
    for root in roots {
        for path in files_under(root) {
            let is_backup = path
                .iter()
                .any(|name| name.to_string_lossy().ends_with(".replaced"));
            let half = whole(&fs::read(&path).unwrap()).is_none();
            if is_provisional(&path, root) && (completed || half || is_backup) {
                return Err(format!("剩下了 {}", path.display()));
            }
        }
    }
    Ok(())
}
