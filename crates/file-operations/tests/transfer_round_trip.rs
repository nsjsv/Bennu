//! 复制、移动完，两边和照规矩一样一样摆出来的比：内容、权限、时间、链接、标签，没多没少。
//!
//! 随便种一棵树，目标里随便有些同名的，每一项随便挑一种冲突答案。平时只跑一次，改了复制、移动跑一阵：
//! `ROUND_TRIP_FOLDERS=<文件夹>[:<另一块盘上的文件夹>] ROUND_TRIP_SECONDS=40 cargo test -p file-operations --test
//! transfer_round_trip`，`ROUND_TRIP_SEED` 是从哪个种子起。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use file_core::TransferConflictStrategy;
use file_operations::{
    run_file_operation, CompletedTransfer, FileOperationCompletion, FileOperationOutcome,
    FileOperationQueue, QueuedFileOperation, QueuedTransfer,
};

#[path = "../../file-core/tests/core/planted.rs"]
mod planted;

use planted::{assert_same, grown, make_removable, plant, plant_one, Dice, Planted};

type Tree = BTreeMap<PathBuf, Planted>;

/// 目标里原来就有的：和源里同名的，一样的、换了种类的、少了几个的，再加几个不相干的。
fn plant_cousin(dice: &mut Dice, source: &Path, target: &Path, depth: usize) {
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let path = target.join(entry.file_name());
        match dice.roll(5) {
            0 | 1 => {}
            2 | 3 if entry.file_type().unwrap().is_dir() => {
                fs::create_dir(&path).unwrap();
                plant_cousin(dice, &entry.path(), &path, depth + 1);
            }
            _ => plant_one(dice, &path, depth + 1, true),
        }
    }
    plant(dice, target, depth + 1, true);
}

/// 照规矩一样一样摆。
struct Expected {
    source: Tree,
    target: Tree,
    /// 里面多了、少了东西的文件夹：时间跟着变，变成几点说不准。
    stirred: BTreeSet<PathBuf>,
    moving: bool,
}

fn subtree(tree: &Tree, root: &Path) -> Vec<PathBuf> {
    let inside = tree.keys().filter(|path| path.starts_with(root));
    inside.cloned().collect()
}

impl Expected {
    fn place(&mut self, from: &Path, to: &Path) {
        for path in subtree(&self.target, to) {
            self.target.remove(&path);
        }
        for path in subtree(&self.source, from) {
            let inside = path.strip_prefix(from).unwrap();
            let to = match inside.as_os_str().is_empty() {
                true => to.to_path_buf(),
                false => to.join(inside),
            };
            self.target.insert(to, self.source[&path].clone());
            if self.moving {
                self.source.remove(&path);
            }
        }
        self.stirred
            .extend([from, to].map(|path| path.parent().unwrap().to_path_buf()));
    }

    /// 文件夹并进文件夹；别的撞名就留着。
    fn merge(&mut self, from: &Path, to: &Path) {
        if self.source[from].kind != 'd' || self.target[to].kind != 'd' {
            return;
        }
        let children: Vec<_> = self
            .source
            .keys()
            .filter(|path| path.parent() == Some(from))
            .cloned()
            .collect();
        for child in children {
            let to = to.join(child.file_name().unwrap());
            if self.target.contains_key(&to) {
                self.merge(&child, &to);
            } else {
                self.place(&child, &to);
            }
        }
        if self.moving && subtree(&self.source, from) == [from] {
            self.source.remove(from);
            self.stirred.insert(from.parent().unwrap().to_path_buf());
        }
    }
}

fn without_times(mut tree: Tree, stirred: &BTreeSet<PathBuf>) -> Tree {
    for path in stirred {
        if let Some(folder) = tree.get_mut(path) {
            folder.modified = (0, 0);
        }
    }
    tree
}

async fn carry_out(operation: QueuedFileOperation) -> Vec<CompletedTransfer> {
    let mut queue = FileOperationQueue::new();
    queue.enqueue(operation);
    let running = queue.poll_driver_launch().unwrap();
    let (events, mut received) = tokio::sync::mpsc::channel(64);
    let drain = tokio::spawn(async move { while received.recv().await.is_some() {} });
    let completion = run_file_operation(running, events).await;
    drain.await.unwrap();
    match completion {
        FileOperationCompletion::Succeeded(
            FileOperationOutcome::Copy {
                transfers,
                left_behind,
                metadata_loss,
                ..
            }
            | FileOperationOutcome::Move {
                transfers,
                left_behind,
                metadata_loss,
                ..
            },
        ) => {
            assert!(metadata_loss.is_empty(), "{metadata_loss:?}");
            assert_eq!(left_behind, Vec::<PathBuf>::new());
            transfers
        }
        stopped => panic!("{stopped:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whatever_is_copied_or_moved_arrives_the_same() {
    let asked = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|given| given.parse().expect("整数"))
    };
    let lasting = Duration::from_secs(asked("ROUND_TRIP_SECONDS").unwrap_or(0));
    let mut seed: u64 = asked("ROUND_TRIP_SEED").unwrap_or(1);
    let folders: Vec<PathBuf> = std::env::var_os("ROUND_TRIP_FOLDERS").map_or_else(
        || vec![std::env::temp_dir()],
        |folders| std::env::split_paths(&folders).collect(),
    );
    let started = Instant::now();
    loop {
        for moving in [false, true] {
            arrives_the_same(seed, moving, &folders).await;
        }
        seed += 1;
        if started.elapsed() >= lasting {
            break;
        }
    }
}

async fn arrives_the_same(seed: u64, moving: bool, folders: &[PathBuf]) {
    let which = format!("种子 {seed} {}", if moving { "移动" } else { "复制" });
    println!("{which}");
    let dice = &mut Dice::seeded(seed);
    let source = tempfile::tempdir_in(&folders[0]).unwrap();
    let target = tempfile::tempdir_in(folders.last().unwrap()).unwrap();
    plant(dice, source.path(), 0, true);
    plant_cousin(dice, source.path(), target.path(), 0);
    // 只读的文件夹里拿不走、放不进东西，那是该报的错。
    make_removable(target.path());
    if moving {
        make_removable(source.path());
    }

    let mut expected = Expected {
        source: grown(source.path()),
        target: grown(target.path()),
        stirred: BTreeSet::new(),
        moving,
    };
    let tops = expected.source.keys();
    let transfers: Vec<_> = tops
        .filter(|path| path.components().count() == 1)
        .map(|name| QueuedTransfer {
            source: source.path().join(name),
            target: target.path().join(name),
            conflict_strategy: match expected.target.contains_key(name) {
                false => TransferConflictStrategy::Fail,
                true => dice.pick(&[
                    TransferConflictStrategy::Replace,
                    TransferConflictStrategy::Skip,
                    TransferConflictStrategy::KeepBoth,
                    TransferConflictStrategy::Merge,
                    TransferConflictStrategy::Merge,
                ]),
            },
        })
        .collect();

    let done = carry_out(match moving {
        true => QueuedFileOperation::Move {
            transfers: transfers.clone(),
        },
        false => QueuedFileOperation::Copy {
            transfers: transfers.clone(),
        },
    })
    .await;

    for transfer in &transfers {
        let name = Path::new(transfer.source.file_name().unwrap());
        match transfer.conflict_strategy {
            TransferConflictStrategy::Skip => {}
            TransferConflictStrategy::Merge => expected.merge(name, name),
            TransferConflictStrategy::Fail | TransferConflictStrategy::Replace => {
                expected.place(name, name)
            }
            TransferConflictStrategy::KeepBoth => {
                let placed = done
                    .iter()
                    .find(|done| done.source == transfer.source)
                    .unwrap();
                let numbered = placed.target.strip_prefix(target.path()).unwrap();
                assert!(!expected.target.contains_key(numbered), "{which}");
                expected.place(name, numbered);
            }
        }
    }
    let strategies: Vec<_> = transfers
        .iter()
        .map(|transfer| (transfer.source.file_name(), transfer.conflict_strategy))
        .collect();
    let stirred = &expected.stirred;
    for (side, expected, folder) in [
        ("目标", expected.target, &target),
        ("源", expected.source, &source),
    ] {
        assert_same(
            &without_times(expected, stirred),
            &without_times(grown(folder.path()), stirred),
            &format!("{which} {side} {strategies:?}"),
        );
    }
    make_removable(source.path());
    make_removable(target.path());
}
