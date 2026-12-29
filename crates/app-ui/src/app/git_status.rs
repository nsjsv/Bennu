//! 显示着的目录在 git 仓库里时，名字旁标出改动。update 出口看一次显示着哪些目录：新目录先在后台
//! 找仓库，同一仓库的显示目录合成一次 `git status`。目录有变化、仓库目录（`git add`、提交）有变化、
//! 主窗口重新拿到焦点时重读；一个仓库同时只读一次，读的时候又变了就读完再来。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use file_core::git_status::{
    find_git_work_tree, read_git_status, GitChange, GitEntryStatus, GitStatusError,
    GitStatusSnapshot, GitTone, GitWorkTree,
};
use file_core::{DirectoryEntry, DirectoryEntryChanges, FileKind, ResolvedEntryChange};
use crate::subscription::Subscription;
use crate::task::Task;

use super::FileBrowser;
use crate::model::Message;

/// 大仓库读不完就放弃这次，不让一个 git 进程一直占着 CPU。
const GIT_STATUS_TIMEOUT: Duration = Duration::from_secs(5);
/// 过期后先等这么久再读：一次 checkout、构建会连着报很多变化。
const GIT_STATUS_SETTLE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
pub(crate) enum GitStatusMessage {
    WorkTreeFound(PathBuf, Option<GitWorkTree>),
    StatusRead {
        root: PathBuf,
        read: u64,
        scopes: Vec<PathBuf>,
        outcome: Result<Arc<GitStatusSnapshot>, GitStatusError>,
    },
    /// 仓库目录里有变化：暂存、提交、切分支。
    GitDirChanged(PathBuf),
    /// 显示着的这个文件夹里，仓库建了、没了，或者忽略规则改了。
    RepositoryTouched(PathBuf),
}

/// 不显示隐藏文件时列表用不着的变化不往上报，而 `.git`、`.gitignore` 正好是隐藏的，单独认出来。
/// 要整个重读的时候说不准有没有它们，也算。
pub(super) fn touches_repository(change: &ResolvedEntryChange) -> bool {
    let read_by_git = |path: &Path| {
        path.file_name()
            .is_some_and(|name| name == ".git" || name == ".gitignore")
    };
    match change {
        ResolvedEntryChange::Added(entry) | ResolvedEntryChange::ContentChanged(entry) => {
            read_by_git(entry.path())
        }
        ResolvedEntryChange::Removed { path } => read_by_git(path),
        ResolvedEntryChange::Renamed { from, to } => read_by_git(from) || read_by_git(to.path()),
        ResolvedEntryChange::RescanRequired => true,
    }
}

/// 名字旁画什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitMark {
    /// 文件：字母说改了什么，轻重说暂存了没有。
    Letter(&'static str, GitTone),
    /// 文件夹里有改动（或整个文件夹没跟踪）：最重的那个。
    Folder(GitTone),
}

/// 被忽略的不标字母（它画淡）。
fn file_mark(status: GitEntryStatus) -> Option<GitMark> {
    let letter = match status {
        GitEntryStatus::Changed { change, .. } => match change {
            GitChange::Added => "A",
            GitChange::Modified => "M",
            GitChange::Renamed => "R",
            GitChange::Deleted => "D",
        },
        GitEntryStatus::Conflicted => "C",
        GitEntryStatus::Untracked => "U",
        GitEntryStatus::Ignored => return None,
    };
    Some(GitMark::Letter(letter, status.tone()?))
}

#[derive(Debug, Default)]
pub(crate) struct GitStatusState {
    /// 系统里没有 `git`：之后什么都不做。
    git_missing: bool,
    /// 显示着的目录在哪个工作树里（`None` 是不在仓库里）。只留显示着的。
    work_tree_of: HashMap<PathBuf, Option<GitWorkTree>>,
    /// 要（再）找一遍仓库的。找到以前照原来的画，标记不闪；正在找的等找完再找。
    to_find: HashSet<PathBuf>,
    finding: HashSet<PathBuf>,
    work_trees: HashMap<PathBuf, WorkTreeStatus>,
    /// 上次看到的显示目录（排好序）：没变、也没有要读的就什么都不做。
    displayed: Vec<PathBuf>,
    next_read: u64,
}

#[derive(Debug)]
struct WorkTreeStatus {
    work_tree: GitWorkTree,
    /// 这个工作树里显示着的目录，去掉被别的包含的。
    scopes: Vec<PathBuf>,
    /// 上一次读完的范围；读成功了才有 `snapshot`。读失败也算读过，等有变化再试。
    last_read: Option<(Vec<PathBuf>, Option<Arc<GitStatusSnapshot>>)>,
    reading: Option<u64>,
    stale: bool,
    /// 读超时了：这一轮显示里不再自动重读，离开再回来才试。
    gave_up: bool,
}

impl WorkTreeStatus {
    fn new(work_tree: GitWorkTree) -> Self {
        Self {
            work_tree,
            scopes: Vec::new(),
            last_read: None,
            reading: None,
            stale: false,
            gave_up: false,
        }
    }

    /// 现在该读吗、先等多久：有显示着的目录还没读过就马上读；过期了等一会儿再读。
    fn read_due(&self) -> Option<Duration> {
        if self.reading.is_some() || self.gave_up {
            return None;
        }
        let covered = self.last_read.as_ref().is_some_and(|(read, _)| {
            self.scopes
                .iter()
                .all(|scope| read.iter().any(|done| scope.starts_with(done)))
        });
        if !covered {
            Some(Duration::ZERO)
        } else if self.stale {
            Some(GIT_STATUS_SETTLE)
        } else {
            None
        }
    }

    fn snapshot(&self) -> Option<&GitStatusSnapshot> {
        self.last_read.as_ref()?.1.as_deref()
    }
}

impl GitStatusState {
    fn work_tree_status(&self, directory: &Path) -> Option<&WorkTreeStatus> {
        let work_tree = self.work_tree_of.get(directory)?.as_ref()?;
        self.work_trees.get(&work_tree.root)
    }

    /// 按显示着的目录重新分组：每个工作树取显示目录里各自最上面的那些，不再显示的工作树丢掉。
    /// `displayed` 排好序，上层目录在前。
    fn regroup(&mut self) {
        let mut grouped: HashMap<PathBuf, (GitWorkTree, Vec<PathBuf>)> = HashMap::new();
        for directory in &self.displayed {
            let Some(Some(work_tree)) = self.work_tree_of.get(directory) else {
                continue;
            };
            let (_, scopes) = grouped
                .entry(work_tree.root.clone())
                .or_insert_with(|| (work_tree.clone(), Vec::new()));
            if !scopes.iter().any(|scope| directory.starts_with(scope)) {
                scopes.push(directory.clone());
            }
        }
        self.work_trees.retain(|root, _| grouped.contains_key(root));
        for (root, (work_tree, scopes)) in grouped {
            self.work_trees
                .entry(root)
                .or_insert_with(|| WorkTreeStatus::new(work_tree))
                .scopes = scopes;
        }
    }

    fn start_due_searches(&mut self) -> Vec<Task<Message>> {
        let finding = &mut self.finding;
        self.to_find
            .extract_if(|directory| finding.insert(directory.clone()))
            .map(find_work_tree_task)
            .collect()
    }

    fn start_due_reads(&mut self) -> Vec<Task<Message>> {
        let mut tasks = Vec::new();
        for (root, status) in &mut self.work_trees {
            if let Some(delay) = status.read_due() {
                self.next_read += 1;
                tasks.push(start_read(root.clone(), status, self.next_read, delay));
            }
        }
        tasks
    }
}

impl FileBrowser {
    /// update 出口：显示着的目录变了就找仓库、重新分组；有仓库该读了就读。
    pub(super) fn sync_git_status(&mut self) -> Task<Message> {
        if self.git_status.git_missing {
            return Task::none();
        }
        let mut displayed = self
            .displayed_directories()
            .filter(|directory| !self.path_is_remote_mount(directory))
            .collect::<Vec<_>>();
        displayed.sort();
        displayed.dedup();
        let state = &mut self.git_status;
        if displayed != state.displayed {
            state.displayed = displayed;
            let displayed = &state.displayed;
            state
                .work_tree_of
                .retain(|directory, _| displayed.binary_search(directory).is_ok());
            let new = displayed.iter().filter(|directory| {
                !state.work_tree_of.contains_key(*directory) && !state.finding.contains(*directory)
            });
            state.to_find.extend(new.cloned());
            state.regroup();
        }
        let mut tasks = state.start_due_searches();
        tasks.extend(state.start_due_reads());
        Task::batch(tasks)
    }

    pub(super) fn handle_git_status_message(&mut self, message: GitStatusMessage) -> Task<Message> {
        let state = &mut self.git_status;
        match message {
            GitStatusMessage::WorkTreeFound(directory, work_tree) => {
                state.finding.remove(&directory);
                if state.displayed.binary_search(&directory).is_ok() {
                    state.work_tree_of.insert(directory, work_tree);
                    state.regroup();
                }
            }
            GitStatusMessage::StatusRead {
                root,
                read,
                scopes,
                outcome,
            } => {
                let Some(status) = state.work_trees.get_mut(&root) else {
                    return Task::none();
                };
                if status.reading != Some(read) {
                    return Task::none();
                }
                status.reading = None;
                match outcome {
                    Ok(snapshot) => status.last_read = Some((scopes, Some(snapshot))),
                    Err(GitStatusError::GitMissing) => {
                        *state = GitStatusState {
                            git_missing: true,
                            ..GitStatusState::default()
                        };
                    }
                    Err(GitStatusError::TimedOut) => {
                        tracing::info!(
                            target: "app_ui::git_status",
                            root = %root.display(),
                            "git status took too long; not shown for this repository"
                        );
                        status.gave_up = true;
                        status.last_read = Some((scopes, None));
                    }
                    Err(GitStatusError::Failed(reason)) => {
                        tracing::debug!(
                            target: "app_ui::git_status",
                            root = %root.display(),
                            %reason,
                            "git status failed"
                        );
                        status.last_read = Some((scopes, None));
                    }
                }
            }
            GitStatusMessage::GitDirChanged(root) => {
                if let Some(status) = state.work_trees.get_mut(&root) {
                    status.stale = true;
                }
            }
            GitStatusMessage::RepositoryTouched(directory) => {
                let below = state.displayed.iter();
                let below = below.filter(|displayed| displayed.starts_with(&directory));
                state.to_find.extend(below.cloned());
                if let Some(Some(work_tree)) = state.work_tree_of.get(&directory) {
                    if let Some(status) = state.work_trees.get_mut(&work_tree.root) {
                        status.stale = true;
                    }
                }
            }
        }
        Task::none()
    }

    /// 显示着的目录里有变化。被忽略的条目怎么变都不改状态（构建产物、日志一直在写），不为它们重读。
    pub(super) fn note_git_directory_changes(&mut self, observed: &DirectoryEntryChanges) {
        let state = &mut self.git_status;
        let Some(Some(work_tree)) = state.work_tree_of.get(&observed.directory) else {
            return;
        };
        let Some(status) = state.work_trees.get_mut(&work_tree.root) else {
            return;
        };
        let ignored = |path: &Path| {
            status.snapshot().is_some_and(|snapshot| {
                snapshot.entry_status(path) == Some(GitEntryStatus::Ignored)
            })
        };
        let matters = observed.changes.iter().any(|change| match change {
            ResolvedEntryChange::Added(entry) | ResolvedEntryChange::ContentChanged(entry) => {
                !ignored(entry.path())
            }
            ResolvedEntryChange::Removed { path } => !ignored(path),
            ResolvedEntryChange::Renamed { from, to } => !ignored(from) || !ignored(to.path()),
            ResolvedEntryChange::RescanRequired => true,
        });
        if matters {
            status.stale = true;
        }
    }

    /// 回到窗口时外面可能刚提交过、改过子文件夹里的文件、在上面哪一级建了仓库：都重读、重找一遍。
    pub(super) fn note_git_focus_returned(&mut self) {
        let displayed = self.git_status.displayed.iter().cloned();
        self.git_status.to_find.extend(displayed);
        for status in self.git_status.work_trees.values_mut() {
            status.stale = true;
        }
    }

    /// 每个正在显示的仓库看着它的仓库目录。
    pub(super) fn git_dir_watch_subscriptions(&self) -> Vec<Subscription<Message>> {
        self.git_status
            .work_trees
            .values()
            .filter(|status| !status.gave_up)
            .map(|status| super::runtime::git_dir_watch_subscription(status.work_tree.clone()))
            .collect()
    }

    /// 名字旁的标记。条目所在的目录得是显示着的、在仓库里、读过了。
    pub(crate) fn git_mark(&self, entry: &DirectoryEntry) -> Option<GitMark> {
        let snapshot = self
            .git_status
            .work_tree_status(entry.path().parent()?)?
            .snapshot()?;
        let status = snapshot.entry_status(entry.path());
        if entry.kind() == FileKind::Directory {
            return match status {
                Some(GitEntryStatus::Ignored) => None,
                Some(status) => status.tone().map(GitMark::Folder),
                None => snapshot.folder_tone(entry.path()).map(GitMark::Folder),
            };
        }
        status.and_then(file_mark)
    }

    /// 被 `.gitignore` 忽略的条目画淡一些。
    pub(crate) fn git_ignores(&self, path: &Path) -> bool {
        path.parent()
            .and_then(|directory| self.git_status.work_tree_status(directory))
            .and_then(WorkTreeStatus::snapshot)
            .is_some_and(|snapshot| snapshot.entry_status(path) == Some(GitEntryStatus::Ignored))
    }
}

fn find_work_tree_task(directory: PathBuf) -> Task<Message> {
    Task::perform(
        async move {
            let searched = directory.clone();
            let work_tree = tokio::task::spawn_blocking(move || find_git_work_tree(&searched))
                .await
                .unwrap_or_default();
            (directory, work_tree)
        },
        |(directory, work_tree)| {
            Message::GitStatus(GitStatusMessage::WorkTreeFound(directory, work_tree))
        },
    )
}

fn start_read(
    root: PathBuf,
    status: &mut WorkTreeStatus,
    read: u64,
    delay: Duration,
) -> Task<Message> {
    status.reading = Some(read);
    status.stale = false;
    let work_tree = status.work_tree.clone();
    let scopes = status.scopes.clone();
    Task::perform(
        async move {
            tokio::time::sleep(delay).await;
            let outcome = read_git_status(&work_tree, &scopes, GIT_STATUS_TIMEOUT)
                .await
                .map(Arc::new);
            (scopes, outcome)
        },
        move |(scopes, outcome)| {
            Message::GitStatus(GitStatusMessage::StatusRead {
                root,
                read,
                scopes,
                outcome,
            })
        },
    )
}

#[cfg(test)]
#[path = "git_status_tests.rs"]
mod tests;
