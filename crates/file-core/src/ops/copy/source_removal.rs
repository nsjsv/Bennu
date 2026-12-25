//! 跨盘移动怎么删源：放好的先只记下；全部放完、目标盘的内容真写到盘上之后，核对源从开始复制到现在没被改过
//! 才删。目录等子项都删了再删，里面还有东西（合并时跳过的、移动期间新出现的）就留着它。
//!
//! 边放边删会丢东西：内容还在内存里没写到盘上时断电、拔盘，源已经没了，目标是空的。
//!
//! 整个放好的文件夹先一步改成隐藏名再删，源要么整个在、要么整个不在：删到一半被杀、断电、取消，剩下半个看着正常的源，
//! 用户照样再移动一次、选了替换，就拿这半个把那边完整的换掉了。改名写到盘上了才开始删：没有日志的文件系统（FAT）上，
//! 改名和里面的删除谁先写下去不一定，这时断电、拔盘还是剩半个。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::entry_naming::{entry_name_candidates, hidden_sibling_path};
use crate::{EntryNameKind, FileError};

use super::super::entry_moves::{move_without_replacing, SystemEntryFilesystem};
use super::super::rename_noreplace::NoReplaceRenameError;
use super::super::transfer_object::TransferSourceObject;
use super::super::{rebased_path, run_blocking};
use super::placement::move_error;
use super::FileOperationControls;

/// 放好之后源怎么办：复制留着；跨盘移动记下，等刷盘之后删。
#[derive(Clone, Copy)]
pub(super) enum SourceAfterPlacement<'a> {
    Keep,
    RemoveLater(&'a MovedSources),
}

/// 一次移动任务写过的文件系统，一个任务共用一份：一批里有上万项时各开各的会把描述符用完。
///
/// 写之前就打开：内核把写盘失败报给出错之前打开的描述符，放完再开就看不到放的途中出的错。
#[derive(Debug, Default)]
pub struct WrittenFilesystems {
    by_device: Mutex<BTreeMap<u64, Arc<WrittenDirectory>>>,
    /// 写过自己打不开的目录（以管理员身份写的）：不知道在哪个文件系统上，刷盘时全部刷。
    wrote_out_of_reach: AtomicBool,
}

#[derive(Debug)]
struct WrittenDirectory {
    path: PathBuf,
    handle: File,
}

impl WrittenFilesystems {
    /// 往 `directory` 里写之前先记下。
    pub fn watch(&self, directory: &Path) -> io::Result<()> {
        match self.watch_filesystem_of(directory) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                self.wrote_out_of_reach.store(true, Ordering::Relaxed);
                Ok(())
            }
            watched => watched,
        }
    }

    fn watch_filesystem_of(&self, directory: &Path) -> io::Result<()> {
        let device = std::fs::metadata(directory)?.dev();
        let mut by_device = self
            .by_device
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let std::collections::btree_map::Entry::Vacant(entry) = by_device.entry(device) {
            entry.insert(Arc::new(WrittenDirectory {
                path: directory.to_path_buf(),
                handle: open_on_filesystem(directory, device)?,
            }));
        }
        Ok(())
    }

    /// 等写过的都真到盘上。写不下去（盘坏了、拔了）时报错，源都还在；等的时候可以取消。
    pub async fn flush(&self, controls: &mut FileOperationControls) -> Result<(), FileError> {
        let written = self
            .by_device
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let wrote_out_of_reach = self.wrote_out_of_reach.load(Ordering::Relaxed);
        let flushed = run_blocking(move || {
            if wrote_out_of_reach {
                rustix::fs::sync();
            }
            for directory in written {
                flush_filesystem(&directory.handle).map_err(|source| FileError::Flush {
                    path: directory.path.clone(),
                    source,
                })?;
            }
            Ok(())
        });
        tokio::select! {
            flushed = flushed => flushed,
            interruption = controls.interrupted() => Err(interruption),
        }
    }
}

/// `directory` 自己不让打开（以管理员身份往里写的）就打开它上面同一个文件系统的：刷盘、报错都一样，全部刷则
/// 听不到写盘失败。
fn open_on_filesystem(directory: &Path, device: u64) -> io::Result<File> {
    let mut refused = None;
    for ancestor in directory.ancestors() {
        if std::fs::metadata(ancestor)?.dev() != device {
            break;
        }
        match File::open(ancestor) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => refused = Some(error),
            opened => return opened,
        }
    }
    Err(refused.expect("自己就在这个文件系统上，至少试过一次"))
}

/// 盘已经没了的文件系统，有的（exFAT、旧内核上的 ext4）`syncfs` 什么也不写就说好了；`fsync` 会报错，再问它一声。
fn flush_filesystem(directory: &File) -> io::Result<()> {
    rustix::fs::syncfs(directory)?;
    flush_directory(directory)
}

fn flush_directory(directory: &File) -> io::Result<()> {
    match rustix::fs::fsync(directory) {
        // 这个文件系统的目录不能单独刷。
        Err(rustix::io::Errno::INVAL) => Ok(()),
        flushed => Ok(flushed?),
    }
}

/// 一项移动里已经放好、等着删的源。
#[derive(Debug)]
pub struct MovedSources {
    written: Arc<WrittenFilesystems>,
    /// 放好的先后：子项总在装着它的目录之前，按这个顺序删，删目录时它已经空了。
    placed: Mutex<Vec<PlacedSource>>,
}

#[derive(Debug)]
enum PlacedSource {
    Item {
        source: PathBuf,
        target: PathBuf,
        snapshot: SourceSnapshot,
    },
    Directory(PathBuf),
    /// 整个放好的一个文件夹：里面的（和它自己）一起删。
    Tree {
        root: PathBuf,
        inside: Vec<PlacedSource>,
    },
}

impl PlacedSource {
    /// 目标跟着 `staged_root` 换到了 `final_root`。
    fn swapped_in(self, staged_root: &Path, final_root: &Path) -> Self {
        match self {
            Self::Item {
                source,
                target,
                snapshot,
            } => Self::Item {
                source,
                target: rebased_path(target, staged_root, final_root),
                snapshot,
            },
            Self::Directory(source) => Self::Directory(source),
            Self::Tree { root, inside } => Self::Tree {
                root,
                inside: inside
                    .into_iter()
                    .map(|placed| placed.swapped_in(staged_root, final_root))
                    .collect(),
            },
        }
    }

    /// 源现在在 `now` 说的地方（装着它的整个挪开了）；报错时说它原来在哪。
    fn remove(self, now: &dyn Fn(&Path) -> PathBuf) -> Result<(), FileError> {
        match self {
            Self::Item {
                source,
                target,
                snapshot,
            } => remove_unchanged_source(&now(&source), &source, &target, snapshot),
            Self::Directory(source) => remove_emptied_directory(&now(&source), &source),
            Self::Tree { inside, .. } => {
                each_one(inside.into_iter().map(|placed| placed.remove(now)))
            }
        }
    }
}

/// 一个不成不拦其它的，报第一个错。
fn each_one(steps: impl Iterator<Item = Result<(), FileError>>) -> Result<(), FileError> {
    steps.fold(Ok(()), Result::and)
}

/// 正要删的一个源。整个放好的文件夹已经挪到了 `aside`；装着它的文件夹不让改名（它自己是挂载点也一样）的没有，就地删。
struct Removal {
    placed: PlacedSource,
    aside: Option<SetAside>,
}

struct SetAside {
    root: PathBuf,
    hidden: PathBuf,
}

impl Removal {
    fn begin(placed: PlacedSource) -> Self {
        let aside = match &placed {
            PlacedSource::Tree { root, .. } => set_aside(root).map(|hidden| SetAside {
                root: root.clone(),
                hidden,
            }),
            PlacedSource::Item { .. } | PlacedSource::Directory(_) => None,
        };
        Self { placed, aside }
    }

    /// `written_down` 里是改过的名字已经写到盘上的文件夹：一批里的都先改好名，一个文件夹只刷一次。
    fn finish(self, written_down: &mut BTreeSet<PathBuf>) -> Result<(), FileError> {
        let Some(aside) = self.aside else {
            return self.placed.remove(&Path::to_path_buf);
        };
        let removed = aside.write_down(written_down).and_then(|()| {
            self.placed
                .remove(&|source| rebased_path(source.to_path_buf(), &aside.root, &aside.hidden))
        });
        // 还剩着：移动期间改过的、新出现的。
        if std::fs::symlink_metadata(&aside.hidden).is_ok() {
            aside.put_back()?;
        }
        removed
    }

    fn abandon(self) -> Result<(), FileError> {
        self.aside.map_or(Ok(()), |aside| aside.put_back())
    }
}

impl SetAside {
    fn write_down(&self, written_down: &mut BTreeSet<PathBuf>) -> Result<(), FileError> {
        let folder = self.root.parent().expect("改得了名的都在一个文件夹里");
        if written_down.contains(folder) {
            return Ok(());
        }
        std::fs::metadata(folder)
            .and_then(|metadata| open_on_filesystem(folder, metadata.dev()))
            .and_then(|handle| flush_directory(&handle))
            .map_err(|source| FileError::Flush {
                path: folder.to_path_buf(),
                source,
            })?;
        written_down.insert(folder.to_path_buf());
        Ok(())
    }

    fn put_back(&self) -> Result<(), FileError> {
        move_without_replacing(&mut SystemEntryFilesystem, &self.hidden, &self.root)
            .map_err(|error| move_error(&self.hidden, &self.root, error.into_io_error()))
    }
}

/// `directory` 改成同一个文件夹里的隐藏名（`.名字.moved`，有了就加编号），返回改成了什么；改不了的是 `None`。
fn set_aside(directory: &Path) -> Option<PathBuf> {
    let hidden = hidden_sibling_path(directory, ".moved");
    let name = hidden.file_name()?;
    for candidate in entry_name_candidates(name, EntryNameKind::Directory) {
        let aside = hidden.with_file_name(candidate);
        match move_without_replacing(&mut SystemEntryFilesystem, directory, &aside) {
            Ok(()) => return Some(aside),
            Err(NoReplaceRenameError::TargetExists) => {}
            Err(_) => return None,
        }
    }
    None
}

impl MovedSources {
    pub fn new(written: Arc<WrittenFilesystems>) -> Self {
        Self {
            written,
            placed: Mutex::default(),
        }
    }

    /// 同一个文件系统上的移动是改名，没有要删的。
    pub fn is_empty(&self) -> bool {
        self.placed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    /// 接下来要往 `directory` 里写。
    pub(super) async fn will_write_into(
        &self,
        from: &Path,
        directory: &Path,
    ) -> Result<(), FileError> {
        let (written, from, directory) = (
            self.written.clone(),
            from.to_path_buf(),
            directory.to_path_buf(),
        );
        run_blocking(move || {
            written
                .watch(&directory)
                .map_err(|source| move_error(&from, &directory, source))
        })
        .await
    }

    fn record(&self, placed: PlacedSource) {
        self.placed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(placed);
    }

    /// 先另记一份：替换时等换进去、整个文件夹时等里面全放好，才算放好。
    pub(super) fn staged(&self) -> Self {
        Self::new(self.written.clone())
    }

    fn into_placed(self) -> Vec<PlacedSource> {
        self.placed
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn absorb(&self, placed: impl IntoIterator<Item = PlacedSource>) {
        self.placed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(placed);
    }

    /// 替换时先放在 `staged_root` 里的，换到了 `final_root`。
    pub(super) fn absorb_swapped_in(&self, staged: Self, staged_root: &Path, final_root: &Path) {
        let staged = staged.into_placed().into_iter();
        self.absorb(staged.map(|placed| placed.swapped_in(staged_root, final_root)));
    }

    /// 文件夹 `root` 里的（`inside`）全放好了。
    pub(super) fn tree_placed(&self, root: &Path, inside: Self) {
        self.record(PlacedSource::Tree {
            root: root.to_path_buf(),
            inside: inside.into_placed(),
        });
    }

    /// 文件夹放了一半就停了：里面放好的那几个（`inside`）各算各的。
    pub(super) fn tree_interrupted(&self, inside: Self) {
        self.absorb(inside.into_placed());
    }

    /// 目标都到盘上之后（[`WrittenFilesystems::flush`]）才能调。`moves` 每一项一个结果，先后照旧；被改过的留着。一项
    /// 开始删了就删完，东西已经在新地方了；取消、退出时还没开始的回 `Cancelled`、`ApplicationStopping`，源还在原处。
    pub async fn remove_all(
        moves: Vec<Self>,
        controls: &FileOperationControls,
    ) -> Result<Vec<Result<(), FileError>>, FileError> {
        let controls = controls.clone();
        run_blocking(move || {
            let begun = moves
                .into_iter()
                .map(|moved| {
                    let placed = moved.into_placed().into_iter();
                    placed.map(Removal::begin).collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            let mut written_down = BTreeSet::new();
            Ok(begun
                .into_iter()
                .map(|removals| match controls.interruption() {
                    Some(interruption) => {
                        each_one(removals.into_iter().map(Removal::abandon)).and(Err(interruption))
                    }
                    None => each_one(
                        removals
                            .into_iter()
                            .map(|removal| removal.finish(&mut written_down)),
                    ),
                })
                .collect())
        })
        .await
    }
}

impl SourceAfterPlacement<'_> {
    /// 一项放好之后。
    pub(super) fn item_placed(self, from: &Path, to: &Path, source_object: &TransferSourceObject) {
        match self {
            Self::Keep => {}
            Self::RemoveLater(moved) => moved.record(PlacedSource::Item {
                source: from.to_path_buf(),
                target: to.to_path_buf(),
                snapshot: SourceSnapshot::of(&source_object.metadata),
            }),
        }
    }

    /// 一个目录的子项都放好之后。
    pub(super) fn directory_placed(self, source: &Path) {
        match self {
            Self::Keep => {}
            Self::RemoveLater(moved) => {
                moved.record(PlacedSource::Directory(source.to_path_buf()));
            }
        }
    }

    /// 接下来要往已有的 `directory` 里写：它可能是另一个文件系统的挂载点。
    pub(super) async fn will_write_into(
        self,
        from: &Path,
        directory: &Path,
    ) -> Result<(), FileError> {
        match self {
            Self::Keep => Ok(()),
            Self::RemoveLater(moved) => moved.will_write_into(from, directory).await,
        }
    }
}

/// 源现在在 `there`，原来在 `from`。
fn remove_unchanged_source(
    there: &Path,
    from: &Path,
    to: &Path,
    snapshot: SourceSnapshot,
) -> Result<(), FileError> {
    let now = std::fs::symlink_metadata(there).map_err(|source| move_error(from, to, source))?;
    if !snapshot.still_describes(&now) {
        return Err(move_error(
            from,
            to,
            io::Error::other("the source changed while it was being moved; it was kept"),
        ));
    }
    std::fs::remove_file(there).map_err(|source| FileError::Delete {
        path: from.to_path_buf(),
        source,
    })
}

/// 源文件夹现在在 `there`，原来在 `from`。
fn remove_emptied_directory(there: &Path, from: &Path) -> Result<(), FileError> {
    match std::fs::remove_dir(there) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
        Err(error) => Err(FileError::Delete {
            path: from.to_path_buf(),
            source: error,
        }),
    }
}

/// 认一个源有没有被改过要比的几样。只留这几个数，不留整份元数据：每个文件都记一份。
#[derive(Debug, Clone, Copy)]
struct SourceSnapshot {
    device: u64,
    inode: u64,
    len: u64,
    modified: (i64, i64),
    /// 有别的硬链接时不比：先删了另一个名字，这个的变更时间也跟着变。
    changed: Option<(i64, i64)>,
}

impl SourceSnapshot {
    fn of(metadata: &std::fs::Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            len: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.nlink() == 1).then(|| (metadata.ctime(), metadata.ctime_nsec())),
        }
    }

    fn still_describes(&self, now: &std::fs::Metadata) -> bool {
        self.device == now.dev()
            && self.inode == now.ino()
            && self.len == now.len()
            && self.modified == (now.mtime(), now.mtime_nsec())
            && self
                .changed
                .is_none_or(|changed| changed == (now.ctime(), now.ctime_nsec()))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// 以管理员身份往打不开的文件夹里写：同一个文件系统上面那一层打得开，写盘失败照样听得到。
    #[test]
    fn a_folder_that_cannot_be_opened_is_flushed_through_its_parent() {
        let parent = tempfile::tempdir().unwrap();
        let locked = parent.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o300)).unwrap();
        assert!(File::open(&locked).is_err(), "测试不能用 root 跑");

        let written = WrittenFilesystems::default();
        written.watch(&locked).unwrap();

        assert!(!written.wrote_out_of_reach.load(Ordering::Relaxed));
        assert_eq!(written.by_device.lock().unwrap().len(), 1);
    }
}
