//! 随机做一串真的文件操作（有的中途取消），随时撤销、重做，每一步都核对：一个文件都没丢；撤销回到做之前的样子，
//! 重做回到做之后的样子；改了东西又撤不了的，只能是本来就说明撤不了的那几种。
//!
//! 默认不跑：`FILE_MANAGER_UNDO_FOLDERS=<文件夹>[:<另一块盘上的文件夹>] XDG_DATA_HOME=<文件夹>/data
//! FILE_MANAGER_UNDO_SECONDS=60 cargo test --profile fast -p app-ui --bin app-ui -- random_operations --ignored
//! --nocapture`（回收站在 `XDG_DATA_HOME` 里，不碰自己的）。出错时说出种子，`FILE_MANAGER_UNDO_SEED=<种子>` 重来那一次。

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use file_core::{
    read_tags, BatchRenameItem, EntryNameKind, Tag, TagBranch, TagChange, TagColor, TagEdit,
    TagName, TransferConflictStrategy,
};
use file_operations::{
    run_file_operation, FileOperationCompletion, FileOperationFinish, FileOperationQueue, Landing,
    QueuedFileOperation, QueuedTransfer, SymbolicLinkCreation,
};

use super::item::take_left_behind;
use super::tests::work_out;
use super::*;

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Folder(Vec<Tag>),
    File(String, Vec<Tag>),
    Link(PathBuf),
}

type Picture = BTreeMap<PathBuf, Node>;

/// 平常的，和容易写错、撞上编号和临时名的。最后一个占满 255 字节。
fn names() -> Vec<String> {
    let odd = [
        "甲",
        "乙.txt",
        "丙",
        "a.tar.gz",
        ".藏",
        "甲 2",
        "乙 2.txt",
        " 两头空 ",
        "%41%",
        "换\n行",
        "-rf",
        "乙.txt.part",
        "\\",
    ];
    odd.map(str::to_owned)
        .into_iter()
        .chain([format!("{}.txt", "长".repeat(83)) + "xx"])
        .collect()
}

fn look(roots: &[PathBuf]) -> Picture {
    let mut seen = Picture::new();
    let mut folders = roots.to_vec();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            let kind = fs::symlink_metadata(&path).unwrap().file_type();
            let node = if kind.is_symlink() {
                Node::Link(fs::read_link(&path).unwrap())
            } else if kind.is_dir() {
                folders.push(path.clone());
                Node::Folder(read_tags(&path).unwrap())
            } else {
                let text = fs::read_to_string(&path).unwrap();
                let text = format!("{}（长 {}）", text.trim_end(), text.len());
                Node::File(text, read_tags(&path).unwrap())
            };
            seen.insert(path, node);
        }
    }
    seen
}

fn contents(picture: &Picture) -> BTreeSet<&str> {
    let texts = picture.values().filter_map(|node| match node {
        Node::File(text, _) => Some(text.as_str()),
        Node::Folder(_) | Node::Link(_) => None,
    });
    texts.collect()
}

fn difference(before: &Picture, after: &Picture) -> String {
    let gone = before
        .iter()
        .filter(|(path, node)| after.get(*path) != Some(node))
        .map(|(path, node)| format!("  - {} {node:?}", path.display()));
    let new = after
        .iter()
        .filter(|(path, node)| before.get(*path) != Some(node))
        .map(|(path, node)| format!("  + {} {node:?}", path.display()));
    gone.chain(new).collect::<Vec<_>>().join("\n")
}

#[derive(Clone)]
struct Change {
    before: Picture,
    after: Picture,
    /// 停在一半多出来的：撤销收走，重做不再放回来。
    left_behind: Vec<PathBuf>,
}

struct Walk {
    dice: Dice,
    runtime: tokio::runtime::Runtime,
    roots: Vec<PathBuf>,
    trashes: Vec<PathBuf>,
    queue: FileOperationQueue,
    history: FileOperationHistory,
    /// 撤销、重做那两摞里每条做之前、做之后的样子；停在一半的拆开以后就不知道了，是 `None`。
    undoable: Vec<Option<Change>>,
    redoable: Vec<Option<Change>>,
    written: usize,
    log: Vec<String>,
}

impl Walk {
    fn everything(&self) -> Picture {
        look(&[self.roots.clone(), self.trashes.clone()].concat())
    }

    fn write(&mut self, path: &Path) {
        self.written += 1;
        // 有长有短：长的拷起来才来得及在半路取消。
        let length = [0, 0, 0, 200_000][self.dice.roll(4)];
        let text = format!("第 {} 个{}", self.written, " ".repeat(length));
        fs::write(path, text).unwrap();
    }

    fn folders(&self, now: &Picture) -> Vec<PathBuf> {
        let inside = now
            .iter()
            .filter(|(_, node)| matches!(node, Node::Folder(_)));
        let inside = inside.map(|(path, _)| path.clone());
        self.roots.iter().cloned().chain(inside).collect()
    }

    /// 一个文件夹里随便几项。
    fn some_together(&mut self, now: &Picture) -> Vec<PathBuf> {
        let paths: Vec<_> = now.keys().collect();
        let Some(folder) = (!paths.is_empty()).then(|| self.dice.pick(&paths).parent().unwrap())
        else {
            return Vec::new();
        };
        let together: Vec<_> = now
            .keys()
            .filter(|path| path.parent() == Some(folder))
            .cloned()
            .collect();
        let wanted = 1 + self.dice.roll(together.len().min(4));
        let start = self.dice.roll(together.len());
        together
            .into_iter()
            .cycle()
            .skip(start)
            .take(wanted)
            .collect()
    }

    fn transfers(&mut self, now: &Picture) -> Vec<QueuedTransfer> {
        let sources = self.some_together(now);
        let folder = self.dice.pick(&self.folders(now)).clone();
        let place = |source: PathBuf| {
            let target = folder.join(source.file_name().unwrap());
            let strategies = [
                TransferConflictStrategy::KeepBoth,
                TransferConflictStrategy::Skip,
                TransferConflictStrategy::Merge,
                TransferConflictStrategy::Replace,
            ];
            let conflict_strategy = match now.contains_key(&target) {
                true => *self.dice.pick(&strategies),
                false => TransferConflictStrategy::Fail,
            };
            QueuedTransfer {
                source,
                target,
                conflict_strategy,
            }
        };
        sources.into_iter().map(place).collect()
    }

    fn operation(&mut self, now: &Picture) -> QueuedFileOperation {
        let folder = self.dice.pick(&self.folders(now)).clone();
        let some = self.some_together(now);
        if some.is_empty() {
            return QueuedFileOperation::CreateDirectory { parent: folder };
        }
        let names = names();
        match self.dice.roll(19) {
            0..=2 => QueuedFileOperation::Copy {
                transfers: self.transfers(now),
            },
            3..=6 => QueuedFileOperation::Move {
                transfers: self.transfers(now),
            },
            7 => QueuedFileOperation::Rename {
                path: some[0].clone(),
                new_name: match self.dice.roll(8) {
                    0 => OsString::from_vec(b"\xff\xc4\xe3.txt".to_vec()),
                    _ => self.dice.pick(&names).into(),
                },
            },
            8 => QueuedFileOperation::BatchRename {
                items: self.batch_rename(some),
            },
            9 => QueuedFileOperation::CreateDirectory { parent: folder },
            10 => QueuedFileOperation::CreateEmptyFile {
                parent: folder,
                name: self.dice.pick(&names).clone(),
            },
            11 => QueuedFileOperation::CreateDirectories {
                parent: some[0].parent().unwrap().to_owned(),
                names: (0..1 + self.dice.roll(3))
                    .map(|_| match self.dice.roll(6) {
                        0 => "甲/里/面".to_owned(),
                        _ => self.dice.pick(&names).clone(),
                    })
                    .collect(),
                gather_sources: match self.dice.roll(2) {
                    0 => Vec::new(),
                    _ => some,
                },
            },
            12 => QueuedFileOperation::GatherSelectionIntoNewFolder {
                directory: some[0].with_file_name("收在一起"),
                sources: some,
            },
            13 => QueuedFileOperation::CreateSymbolicLinks {
                links: some
                    .into_iter()
                    .map(|target_path| SymbolicLinkCreation {
                        link_path: folder.join(target_path.file_name().unwrap()),
                        name_kind: EntryNameKind::File,
                        target_path,
                    })
                    .collect(),
            },
            14 | 15 => QueuedFileOperation::Trash { paths: some },
            _ => {
                let link = |path: &PathBuf| matches!(now[path], Node::Link(_));
                QueuedFileOperation::ChangeTags {
                    paths: some.into_iter().filter(|path| !link(path)).collect(),
                    change: self.tag_change(),
                }
            }
        }
    }

    fn tag(&mut self) -> Tag {
        let name = self
            .dice
            .pick(&["急", "工作", "工作/发票", "工作/发票/去年", "Aa", "aA"]);
        Tag {
            name: TagName::parse(name).unwrap(),
            color: *self.dice.pick(&TagColor::ALL[..3]),
        }
    }

    fn tag_change(&mut self) -> TagChange {
        let Tag { name, color } = self.tag();
        let branch = TagBranch {
            name,
            color: (self.dice.roll(2) == 0).then_some(color),
        };
        match self.dice.roll(6) {
            0 => TagChange::Remove(branch),
            1 => TagChange::Rename {
                branch,
                to: self.tag().name,
            },
            _ => TagChange::Edits(
                (0..1 + self.dice.roll(3))
                    .map(|_| match self.dice.roll(4) {
                        0 => TagEdit::Remove(self.tag()),
                        1 => TagEdit::Recolor(self.tag(), *self.dice.pick(&TagColor::ALL[..3])),
                        _ => TagEdit::Add(self.tag()),
                    })
                    .collect(),
            ),
        }
    }

    /// 转一圈互换名字，或者都加个头。
    fn batch_rename(&mut self, some: Vec<PathBuf>) -> Vec<BatchRenameItem> {
        let turned = self.dice.roll(2) == 0;
        let to = |index: usize| match turned {
            true => some[(index + 1) % some.len()].clone(),
            false => {
                let name = some[index].file_name().unwrap().to_string_lossy();
                some[index].with_file_name(format!("新{name}"))
            }
        };
        (0..some.len())
            .map(|index| BatchRenameItem {
                from: some[index].clone(),
                to: to(index),
            })
            .collect()
    }

    /// 跑完队列里等着的那一个；`cancel` 是过多久取消。
    fn carry_out(&mut self, cancel: Option<Duration>) -> Option<(u64, FileOperationCompletion)> {
        let running = self.queue.poll_driver_launch()?;
        let id = running.id;
        let queue = &mut self.queue;
        let completion = self.runtime.block_on(async {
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
        });
        let finish = FileOperationFinish::Succeeded(Landing::Nowhere);
        self.queue.finish(id, finish).unwrap();
        self.queue.clear_terminal_tasks();
        self.log.push(format!("    {completion:.600?}"));
        Some((id, completion))
    }

    fn do_something(&mut self) -> Result<(), String> {
        let before = look(&self.roots);
        let operation = self.operation(&before);
        self.log.push(format!("做 {operation:?}"));
        // 换掉的、并进去的撤不了（旧的已经没了、分不出哪些是原来的），链接的撤销没有做。
        let replaces = |transfers: &[QueuedTransfer]| {
            transfers.iter().any(|transfer| {
                matches!(
                    transfer.conflict_strategy,
                    TransferConflictStrategy::Merge | TransferConflictStrategy::Replace
                )
            })
        };
        let cannot_be_undone = match &operation {
            QueuedFileOperation::Copy { transfers } | QueuedFileOperation::Move { transfers } => {
                replaces(transfers)
            }
            QueuedFileOperation::CreateSymbolicLinks { .. } => true,
            _ => false,
        };
        let depth = self.history.depth(HistoryDirection::Undo);
        self.queue.enqueue(operation);
        let cancel = self.maybe_cancel();
        let (_, completion) = self.carry_out(cancel).expect("刚放进去一个");
        let left_behind = take_left_behind(&mut task_end(completion.clone()).outcome());
        self.history.record(task_end(completion));
        let after = look(&self.roots);
        let recorded = self.history.depth(HistoryDirection::Undo) > depth;
        if !self.history.has_entries(HistoryDirection::Redo) {
            self.redoable.clear();
        }
        if !recorded && after != before && !cannot_be_undone {
            let changed = difference(&before, &after);
            return Err(format!("改了东西，却没有可以撤销的：\n{changed}"));
        }
        if recorded {
            let change = Change {
                before,
                after,
                left_behind,
            };
            self.undoable.push((!cannot_be_undone).then_some(change));
        }
        Ok(())
    }

    fn maybe_cancel(&mut self) -> Option<Duration> {
        (self.dice.roll(3) == 0).then(|| Duration::from_micros(self.dice.roll(4_000) as u64))
    }

    /// 按一次撤销、重做，`cancel` 是第一件过多久取消。
    fn press(&mut self, direction: HistoryDirection, mut cancel: Option<Duration>) {
        self.log.push(format!("按 {direction:?}，取消 {cancel:?}"));
        let mut work = self.history.request(direction);
        loop {
            let queue = &mut self.queue;
            work_out(&mut self.history, work, &mut |operation| {
                queue.enqueue(operation)
            });
            let Some((id, completion)) = self.carry_out(cancel.take()) else {
                return;
            };
            work = self.history.accept_replay_end(id, task_end(completion));
        }
    }

    fn replay(&mut self, direction: HistoryDirection) -> Result<(), String> {
        let before = look(&self.roots);
        let name = match direction {
            HistoryDirection::Undo => "撤销",
            HistoryDirection::Redo => "重做",
        };
        let left = self.history.depth(direction);
        let logged = self.log.len();
        // 中途取消的，再按一次接着做完。
        let cancel = self.maybe_cancel();
        self.press(direction, cancel);
        if cancel.is_some() && left > 0 && self.history.depth(direction) == left {
            self.press(direction, None);
        }
        let after = look(&self.roots);
        // 那块盘上没有回收站：撤销时界面问要不要永久删除，这里没有人答。
        let refused = self.log[logged..]
            .iter()
            .any(|line| line.contains("untrashable: [\""));
        let (from, onto) = match direction {
            HistoryDirection::Undo => (&mut self.undoable, &mut self.redoable),
            HistoryDirection::Redo => (&mut self.redoable, &mut self.undoable),
        };
        let Some(change) = from.pop() else {
            return Ok(());
        };
        // 中间插了撤不了的改动，对不上也正常：只看丢没丢。
        let mut known = change.filter(|change| match direction {
            _ if refused => false,
            HistoryDirection::Undo => change.after == before,
            HistoryDirection::Redo => change.before == before,
        });
        let wrong = known.as_ref().and_then(|change| {
            let expected = match direction {
                HistoryDirection::Undo => &change.before,
                HistoryDirection::Redo => &change.after,
            };
            let changed = difference(expected, &after);
            (*expected != after).then(|| format!("{name}以后不是该有的样子：\n{changed}"))
        });
        let onto_depth = self.history.depth(match direction {
            HistoryDirection::Undo => HistoryDirection::Redo,
            HistoryDirection::Redo => HistoryDirection::Undo,
        });
        if let Some(change) = &mut known {
            let left_behind = std::mem::take(&mut change.left_behind);
            let kept = |path: &PathBuf| !left_behind.iter().any(|left| path.starts_with(left));
            change.after.retain(|path, _| kept(path));
        }
        if self.history.depth(direction) < left && onto_depth == onto.len() + 1 {
            onto.push(known);
        } else {
            self.undoable = vec![None; self.history.depth(HistoryDirection::Undo)];
            self.redoable = vec![None; self.history.depth(HistoryDirection::Redo)];
        }
        wrong.map_or(Ok(()), Err)
    }

    fn step(&mut self) -> Result<(), String> {
        let before = self.everything();
        match self.dice.roll(10) {
            0..=2 => self.replay(HistoryDirection::Undo)?,
            3 | 4 => self.replay(HistoryDirection::Redo)?,
            _ => self.do_something()?,
        }
        let after = self.everything();
        let marks = [".part", ".replaced", ".moved", ".bennu-"];
        let provisional = after.keys().find(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with('.') && marks.iter().any(|mark| name.contains(mark))
        });
        if let Some(path) = provisional {
            return Err(format!("留下了半成品 {}", path.display()));
        }
        let (had, has) = (contents(&before), contents(&after));
        let lost: Vec<_> = had
            .difference(&has)
            .filter(|text| !self.replaced(&before, text))
            .collect();
        match lost.is_empty() {
            true => Ok(()),
            false => Err(format!("丢了 {lost:?}")),
        }
    }

    /// `text` 是刚才那一步要换掉的。
    fn replaced(&self, before: &Picture, text: &str) -> bool {
        let replaced = self.log.iter().rev().find(|line| line.starts_with("做"));
        let replacing = replaced.is_some_and(|line| line.contains("Replace"));
        replacing
            && before
                .values()
                .any(|node| matches!(node, Node::File(found, _) if found == text))
    }
}

fn task_end(completion: FileOperationCompletion) -> TaskEnd {
    match completion {
        FileOperationCompletion::Succeeded(outcome) => TaskEnd::Completed(outcome),
        FileOperationCompletion::Canceled(partial) => TaskEnd::Canceled(partial),
        FileOperationCompletion::Failed {
            error,
            partial_outcome: partial,
        } => TaskEnd::Failed { partial, error },
        FileOperationCompletion::RenameRejected { reason, .. } => TaskEnd::Failed {
            partial: FileOperationOutcome::NoHistory,
            error: format!("{reason:?}"),
        },
    }
}

fn walk(seed: u64, folders: &[PathBuf]) -> Result<(), (Vec<String>, String)> {
    let trash = PathBuf::from(std::env::var("XDG_DATA_HOME").unwrap()).join("Trash");
    assert!(trash.starts_with(&folders[0]), "回收站要在测试的文件夹里");
    let mut places = Vec::new();
    for folder in folders {
        let place = tempfile::Builder::new().tempdir_in(folder).unwrap();
        places.push(place);
    }
    let _ = fs::remove_dir_all(&trash);
    let mut walk = Walk {
        dice: Dice(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1),
        runtime: tokio::runtime::Runtime::new().unwrap(),
        roots: places.iter().map(|place| place.path().to_owned()).collect(),
        trashes: vec![trash.join("files")],
        queue: FileOperationQueue::new(),
        history: FileOperationHistory::new(),
        undoable: Vec::new(),
        redoable: Vec::new(),
        written: 0,
        log: Vec::new(),
    };
    for root in walk.roots.clone() {
        for name in ["甲", "丙", "甲/丙"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        for name in [
            "乙.txt",
            "a.tar.gz",
            "甲/乙.txt",
            "甲/丙/乙.txt",
            "丙/乙.txt",
        ] {
            walk.write(&root.join(name));
        }
    }
    for _ in 0..60 {
        if let Err(problem) = walk.step() {
            return Err((walk.log, problem));
        }
    }
    Ok(())
}

#[test]
#[ignore = "要给它文件夹，见文件开头"]
fn random_operations_undo_and_redo_without_losing_anything() {
    let folders = std::env::var("FILE_MANAGER_UNDO_FOLDERS").expect("要给它文件夹");
    let folders: Vec<_> = folders.split(':').map(PathBuf::from).collect();
    let number = |name| std::env::var(name).ok().map(|text| text.parse().unwrap());
    if let Some(seed) = number("FILE_MANAGER_UNDO_SEED") {
        if let Err((log, problem)) = walk(seed, &folders) {
            panic!("{}\n{problem}", log.join("\n"));
        }
        return;
    }
    let seconds = number("FILE_MANAGER_UNDO_SECONDS").unwrap_or(30);
    let (started, mut problems, mut seed) = (Instant::now(), 0, 0);
    while started.elapsed() < Duration::from_secs(seconds) {
        seed += 1;
        if let Err((log, problem)) = walk(seed, &folders) {
            problems += 1;
            // 取消的时刻每次不一样，照种子不一定重来得了：最后几步当场写出来。
            let last_steps = &log[log.len().saturating_sub(8)..];
            println!("种子 {seed}：{problem}\n{}", last_steps.join("\n"));
        }
    }
    println!("走了 {seed} 遍，出错 {problems} 遍");
    assert_eq!(problems, 0);
}
