use std::collections::HashSet;
use std::time::Duration;

use file_core::{compare_entries, sort_entries, EntryMetadata, ScanOptions};
use file_operations::{
    FileOperationFinish, QueuedFileOperation, QueuedTransfer, TransferEntrySnapshot,
};

use super::*;

const BY_NAME: TransferSortOptions = TransferSortOptions {
    field: SortField::Name,
    direction: SortDirection::Ascending,
    directories_first: false,
};

/// 按修改时间排时占位算刚改过的：它落地后的修改时间不知道，任务是刚排的。
#[test]
fn by_time_what_is_on_its_way_counts_as_the_newest() {
    let mut queue = FileOperationQueue::new();
    announce_copies(&mut queue, &["/t/z"]);
    let metadata = EntryMetadata {
        modified: Some(SystemTime::UNIX_EPOCH),
        ..EntryMetadata::default()
    };
    let path = PathBuf::from("/t/a");
    let old = DirectoryEntry::new(path, FileKind::File, metadata, false);
    let entries = DirectoryEntrySnapshot::from(vec![old]);
    let newest_first = TransferSortOptions {
        field: SortField::Modified,
        direction: SortDirection::Descending,
        directories_first: false,
    };
    let placed = place(&IncomingOrders::default(), &queue, &entries, newest_first);
    assert_eq!(shown(&entries, &placed), ["+z", "a"]);
}

/// 执行器报来的一项，排队中；`target` 以 `/` 结尾的是文件夹。
fn queued(target: &str) -> TransferEntrySnapshot {
    TransferEntrySnapshot {
        target: Arc::from(Path::new(target.trim_end_matches('/'))),
        is_directory: target.ends_with('/'),
        completed_bytes: None,
        total_bytes: None,
        state: TransferEntrySnapshotState::Queued,
    }
}

fn completed(target: &str) -> TransferEntrySnapshot {
    TransferEntrySnapshot {
        state: TransferEntrySnapshotState::Completed,
        ..queued(target)
    }
}

fn enqueue(queue: &mut FileOperationQueue, items: Vec<TransferEntrySnapshot>) -> u64 {
    let transfers = (items.iter())
        .map(|item| QueuedTransfer::new(PathBuf::from("/source"), item.target.to_path_buf()))
        .collect();
    let task = queue.enqueue(QueuedFileOperation::Copy { transfers });
    queue.update_incoming(task, items);
    task
}

/// 入队一个复制，并像执行器开头那样报出每一项（排队中，不知道多大）；以 `/` 结尾的是文件夹。
pub(crate) fn announce_copies(queue: &mut FileOperationQueue, targets: &[&str]) -> u64 {
    enqueue(queue, targets.iter().map(|target| queued(target)).collect())
}

fn listing(paths: &[&str]) -> DirectoryEntrySnapshot {
    let entry = |path: &&str| {
        let metadata = EntryMetadata::default();
        DirectoryEntry::new(PathBuf::from(path), FileKind::File, metadata, false)
    };
    paths.iter().map(entry).collect()
}

fn place(
    orders: &IncomingOrders,
    queue: &FileOperationQueue,
    entries: &DirectoryEntrySnapshot,
    sort: TransferSortOptions,
) -> Rc<PlaceholderPlacement> {
    let directory = Path::new("/t");
    let incoming = queue.incoming(directory).expect("有东西传进来");
    orders.placement(directory, incoming, entries, 0, sort)
}

/// 传进 `/t` 的占位按名字排在 `entries` 这几个路径里的哪里。
pub(crate) fn waiting_among(
    queue: &FileOperationQueue,
    entries: &[&str],
) -> Rc<PlaceholderPlacement> {
    place(
        &IncomingOrders::default(),
        queue,
        &listing(entries),
        BY_NAME,
    )
}

/// 条目和占位从上到下的名字，占位前面有个加号。
fn shown(entries: &DirectoryEntrySnapshot, placement: &PlaceholderPlacement) -> Vec<String> {
    let names = |entries: &[DirectoryEntry]| -> Vec<String> {
        let names = entries.iter().map(DirectoryEntry::name);
        names
            .map(|name| name.to_str().unwrap().to_owned())
            .collect()
    };
    let mut rows = Vec::new();
    let mut start = 0;
    for run in &placement.runs {
        rows.extend(names(&entries[start..run.before_entry]));
        let waiting = run.ranks.clone().map(|rank| placement.waiting.member(rank));
        rows.extend(waiting.map(|member| format!("+{}", member.name().to_str().unwrap())));
        start = run.before_entry;
    }
    rows.extend(names(&entries[start..]));
    rows
}

#[test]
fn only_what_the_listing_lacks_gets_a_row_until_its_task_ends() {
    let mut queue = FileOperationQueue::new();
    let first = announce_copies(&mut queue, &["/t/b", "/t/d", "/elsewhere/c"]);
    announce_copies(&mut queue, &["/t/a"]);
    let entries = listing(&["/t/b", "/t/c"]);
    let orders = IncomingOrders::default();
    let placed = place(&orders, &queue, &entries, BY_NAME);
    assert_eq!(shown(&entries, &placed), ["+a", "b", "c", "+d"]);

    let finish = FileOperationFinish::Succeeded(file_operations::Landing::Nowhere);
    queue.finish(first, finish);
    let placed = place(&orders, &queue, &entries, BY_NAME);
    assert_eq!(shown(&entries, &placed), ["+a", "b", "c"]);
}

/// 传完又被删掉的不再冒出来：它在列表里露过面了。报来时就已经传完的也不出占位。
#[test]
fn what_has_landed_never_comes_back_as_a_placeholder() {
    let mut queue = FileOperationQueue::new();
    let task = announce_copies(&mut queue, &["/t/a", "/t/b", "/t/c"]);
    let orders = IncomingOrders::default();
    let landed = listing(&["/t/a"]);
    let placed = place(&orders, &queue, &landed, BY_NAME);
    assert_eq!(shown(&landed, &placed), ["a", "+b", "+c"]);

    queue.update_incoming(task, vec![completed("/t/a"), completed("/t/d")]);
    let deleted = listing(&[]);
    let placed = place(&orders, &queue, &deleted, BY_NAME);
    assert_eq!(shown(&deleted, &placed), ["+b", "+c"]);
}

/// 移动的各项真在复制字节时才报来：后来的排进原来的次序里。
#[test]
fn items_announced_later_join_the_order() {
    let mut queue = FileOperationQueue::new();
    let task = announce_copies(&mut queue, &["/t/d", "/t/b"]);
    let orders = IncomingOrders::default();
    let entries = listing(&["/t/c"]);
    place(&orders, &queue, &entries, BY_NAME);
    queue.update_incoming(task, vec![queued("/t/a"), queued("/t/e")]);
    let placed = place(&orders, &queue, &entries, BY_NAME);
    assert_eq!(shown(&entries, &placed), ["+a", "+b", "c", "+d", "+e"]);
    assert_eq!(placed.waiting.rank_of(Path::new("/t/d")), Some(2));
    assert_eq!(placed.waiting.rank_of(Path::new("/t/c")), None);
}

/// 数完各项多大之后，按大小排的重排一次；进度往前走不重排。
#[test]
fn sizes_reorder_the_placeholders_and_progress_does_not() {
    let mut queue = FileOperationQueue::new();
    let task = announce_copies(&mut queue, &["/t/a", "/t/b"]);
    let orders = IncomingOrders::default();
    let entries = listing(&[]);
    let by_size = TransferSortOptions {
        field: SortField::Size,
        ..BY_NAME
    };
    place(&orders, &queue, &entries, by_size);
    let sized = |target, total| TransferEntrySnapshot {
        total_bytes: Some(total),
        ..queued(target)
    };
    queue.update_incoming(task, vec![sized("/t/a", 9), sized("/t/b", 3)]);
    let placed = place(&orders, &queue, &entries, by_size);
    assert_eq!(shown(&entries, &placed), ["+b", "+a"]);

    let halfway = TransferEntrySnapshot {
        state: TransferEntrySnapshotState::Active,
        completed_bytes: Some(3),
        ..sized("/t/a", 12)
    };
    queue.update_incoming(task, vec![halfway.clone()]);
    let placed = place(&orders, &queue, &entries, by_size);
    let further = TransferEntrySnapshot {
        completed_bytes: Some(6),
        ..halfway
    };
    queue.update_incoming(task, vec![further]);
    assert!(Rc::ptr_eq(
        &placed,
        &place(&orders, &queue, &entries, by_size)
    ));
    let incoming = queue.incoming(Path::new("/t")).unwrap();
    let (member, progress) = incoming.entry(Path::new("/t/a")).unwrap();
    assert!((ring_fraction(member, progress) - 0.5).abs() < 0.001);
}

/// 按名字排的，数完各项多大以后还在原来的地方，知道了多大。
#[test]
fn placeholders_sorted_by_name_stay_put_when_their_sizes_are_known() {
    let mut queue = FileOperationQueue::new();
    let task = announce_copies(&mut queue, &["/t/a", "/t/c"]);
    let orders = IncomingOrders::default();
    let entries = listing(&["/t/b"]);
    let _drawn = place(&orders, &queue, &entries, BY_NAME);

    let sized = TransferEntrySnapshot {
        total_bytes: Some(9),
        ..queued("/t/c")
    };
    queue.update_incoming(task, vec![sized]);

    let placed = place(&orders, &queue, &entries, BY_NAME);
    assert_eq!(shown(&entries, &placed), ["+a", "b", "+c"]);
    assert_eq!(placed.waiting.member(1).total_bytes, Some(9));
    assert!(Rc::ptr_eq(
        &placed,
        &place(&orders, &queue, &entries, BY_NAME)
    ));
}

/// 线性同余，够打乱测试数据。
struct Shuffle(u64);

impl Shuffle {
    fn next(&mut self, below: u64) -> u64 {
        self.0 = (self.0)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }

    fn name(&mut self) -> String {
        let stem = ["a", "B", "c10", "c9", "d", "file", "File", "z"][self.next(8) as usize];
        format!("{stem}{}", self.next(6))
    }

    fn time(&mut self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(self.next(5))
    }
}

/// 一个 `/t` 里的东西：有的已经在列表里，有的正在传进来（`waiting`）。
struct Mixture {
    options: ScanOptions,
    listed: Vec<DirectoryEntry>,
    waiting: Vec<DirectoryEntry>,
}

impl Mixture {
    fn random(shuffle: &mut Shuffle) -> Self {
        let field = [SortField::Name, SortField::Size, SortField::Kind];
        let direction = [SortDirection::Ascending, SortDirection::Descending];
        let options = ScanOptions {
            include_hidden: false,
            revealed_path: None,
            sort_field: field[shuffle.next(3) as usize],
            sort_direction: direction[shuffle.next(2) as usize],
            directories_first: shuffle.next(2) == 0,
        };
        let mut names = HashSet::new();
        let (mut listed, mut waiting) = (Vec::new(), Vec::new());
        for _ in 0..shuffle.next(40) {
            let name = shuffle.name();
            if !names.insert(name.clone()) {
                continue;
            }
            let kind = match shuffle.next(3) {
                0 => FileKind::Directory,
                _ => FileKind::File,
            };
            let metadata = EntryMetadata {
                len: shuffle.next(5),
                modified: Some(shuffle.time()),
                ..EntryMetadata::default()
            };
            let entry = DirectoryEntry::new(Path::new("/t").join(name), kind, metadata, false);
            match shuffle.next(2) {
                0 => waiting.push(entry),
                _ => listed.push(entry),
            }
        }
        sort_entries(&mut listed, &options);
        Self {
            options,
            listed,
            waiting,
        }
    }

    fn sort(&self) -> TransferSortOptions {
        TransferSortOptions {
            field: self.options.sort_field,
            direction: self.options.sort_direction,
            directories_first: self.options.directories_first,
        }
    }

    fn announce(&self, queue: &mut FileOperationQueue) {
        let coming = self.waiting.iter().map(|entry| TransferEntrySnapshot {
            target: Arc::from(entry.path()),
            is_directory: entry.kind() == FileKind::Directory,
            total_bytes: Some(entry.size()),
            ..queued("")
        });
        enqueue(queue, coming.collect());
    }

    /// 占位当成条目和真条目一起整个排一遍，从上到下的名字，占位前面有个加号。
    fn sorted_together(&self) -> Vec<String> {
        let everything = self.listed.iter().chain(&self.waiting);
        let mut everything: Vec<DirectoryEntry> = everything.cloned().collect();
        sort_entries(&mut everything, &self.options);
        let row = |entry: &DirectoryEntry| {
            let name = entry.name().to_str().unwrap();
            let is_waiting = self
                .waiting
                .iter()
                .any(|other| other.path() == entry.path());
            format!("{}{name}", if is_waiting { "+" } else { "" })
        };
        everything.iter().map(row).collect()
    }
}

/// 成段归并和逐个放一样，出来的是同一个次序。
#[test]
fn merging_in_runs_matches_sorting_everything_together() {
    let mut shuffle = Shuffle(7);
    for case in 0..400 {
        let mixture = Mixture::random(&mut shuffle);
        if mixture.waiting.is_empty() {
            continue;
        }
        let mut queue = FileOperationQueue::new();
        mixture.announce(&mut queue);
        let listed = DirectoryEntrySnapshot::from(mixture.listed.clone());
        let sort = mixture.sort();
        let placed = place(&IncomingOrders::default(), &queue, &listed, sort);
        let expected = mixture.sorted_together();
        assert_eq!(shown(&listed, &placed), expected, "case {case}: {sort:?}");
    }
}

/// 列表一批批变（到了的、别处来的、没了的都有），画着的占位跟着挪，和从头排的一样。
#[test]
fn following_the_listing_matches_sorting_everything_together() {
    let directory = Path::new("/t");
    let mut shuffle = Shuffle(11);
    for case in 0..400 {
        let mut mixture = Mixture::random(&mut shuffle);
        let mut queue = FileOperationQueue::new();
        mixture.announce(&mut queue);
        let sort = mixture.sort();
        let orders = IncomingOrders::default();
        let mut listing = DirectoryEntrySnapshot::from(mixture.listed.clone());
        let mut held = queue
            .incoming(directory)
            .map(|_| place(&orders, &queue, &listing, sort));
        while !mixture.waiting.is_empty() {
            let mut arrived = Vec::new();
            for _ in 0..1 + shuffle.next(4) {
                if !mixture.waiting.is_empty() {
                    let landed = shuffle.next(mixture.waiting.len() as u64) as usize;
                    arrived.push(mixture.waiting.swap_remove(landed));
                }
            }
            let foreign = directory.join(format!("{} x", shuffle.name()));
            if shuffle.next(2) == 0 && listing.position(&foreign).is_none() {
                let metadata = EntryMetadata {
                    len: shuffle.next(5),
                    ..EntryMetadata::default()
                };
                arrived.push(DirectoryEntry::new(
                    foreign,
                    FileKind::File,
                    metadata,
                    false,
                ));
            }
            let gone: Vec<PathBuf> = (listing.iter())
                .filter(|_| shuffle.next(4) == 0)
                .map(|entry| entry.path().to_path_buf())
                .collect();
            let edit =
                listing.apply_edit(gone.iter().map(PathBuf::as_path), arrived, |left, right| {
                    compare_entries(left, right, &mixture.options)
                });
            mixture.listed = listing.to_vec();

            orders.follow_edit(directory, &listing, &edit.expect("有到了的"));
            let followed = orders.0.borrow()[directory][0].followed.len();
            assert_eq!(followed, 1, "画着的那份跟着挪好了");
            let placed = place(&orders, &queue, &listing, sort);
            let expected = mixture.sorted_together();
            assert_eq!(shown(&listing, &placed), expected, "case {case}: {sort:?}");
            held = Some(placed);
        }
        drop(held);
    }
}
