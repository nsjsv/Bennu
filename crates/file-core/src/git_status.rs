//! 文件夹里每个条目的 git 状态。用系统的 `git`：用户自己的配置（fsmonitor、safe.directory）照样生效，
//! 不常驻、不占内存；不在仓库里时只往上找 `.git`，不起进程。

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// 一个工作树：`root` 是文件所在的那棵树，`git_dir` 是它的仓库目录（`git add`、提交都改那里）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorkTree {
    pub root: PathBuf,
    pub git_dir: PathBuf,
}

/// 从目录往上找 `.git`：一个目录，或工作树、子模块那种写着 `gitdir: …` 的文件。
/// 在仓库目录（`.git`）里面的不算：那里没有可显示的状态。
pub fn find_git_work_tree(directory: &Path) -> Option<GitWorkTree> {
    if directory
        .components()
        .any(|component| component == Component::Normal(OsStr::new(".git")))
    {
        return None;
    }
    directory.ancestors().find_map(|root| {
        let marker = root.join(".git");
        let metadata = std::fs::symlink_metadata(&marker).ok()?;
        let git_dir = if metadata.is_dir() {
            marker
        } else {
            let text = std::fs::read_to_string(&marker).ok()?;
            let target = Path::new(text.strip_prefix("gitdir:")?.trim());
            root.join(target)
        };
        Some(GitWorkTree {
            root: root.to_path_buf(),
            git_dir,
        })
    })
}

/// 和上次提交比改了什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitChange {
    Added,
    Modified,
    Renamed,
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitEntryStatus {
    /// `fully_staged`：改动全都 `git add` 过了，提交就是它。
    Changed {
        change: GitChange,
        fully_staged: bool,
    },
    Conflicted,
    Untracked,
    Ignored,
}

/// 一眼要看出的轻重，从轻到重；文件夹取里面最重的那个。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GitTone {
    Staged,
    Untracked,
    Unstaged,
    Conflict,
}

impl GitEntryStatus {
    /// 被忽略的没有轻重：它不算改动，文件夹也不因它被标出。
    pub fn tone(self) -> Option<GitTone> {
        match self {
            Self::Changed {
                fully_staged: true, ..
            } => Some(GitTone::Staged),
            Self::Changed { .. } => Some(GitTone::Unstaged),
            Self::Conflicted => Some(GitTone::Conflict),
            Self::Untracked => Some(GitTone::Untracked),
            Self::Ignored => None,
        }
    }
}

/// 一次 `git status` 读到的：报出来的路径、整个没跟踪 / 被忽略的文件夹（里面的条目随它）、
/// 每个改动所在的各级文件夹最重的轻重。读一次算好，画的时候只查表。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GitStatusSnapshot {
    entries: HashMap<PathBuf, GitEntryStatus>,
    whole_folders: HashMap<PathBuf, GitEntryStatus>,
    folder_tones: HashMap<PathBuf, GitTone>,
}

impl GitStatusSnapshot {
    /// `output` 是 `git status --porcelain=v2 -z` 的输出，路径相对 `root`。
    pub fn parse(root: &Path, output: &[u8]) -> Self {
        let mut snapshot = Self::default();
        let mut records = output.split(|byte| *byte == 0);
        while let Some(record) = records.next() {
            let Some((path, status)) = parse_record(record, &mut records) else {
                continue;
            };
            let whole_folder = path.ends_with(b"/");
            let path = root.join(OsStr::from_bytes(path.strip_suffix(b"/").unwrap_or(path)));
            snapshot.record(path, status, whole_folder, root);
        }
        snapshot
    }

    fn record(&mut self, path: PathBuf, status: GitEntryStatus, whole_folder: bool, root: &Path) {
        if let Some(tone) = status.tone() {
            for folder in path
                .ancestors()
                .skip(1)
                .take_while(|folder| *folder != root)
            {
                let strongest = self
                    .folder_tones
                    .entry(folder.to_path_buf())
                    .or_insert(tone);
                *strongest = (*strongest).max(tone);
            }
        }
        if whole_folder {
            self.whole_folders.insert(path.clone(), status);
        }
        self.entries.insert(path, status);
    }

    /// 这一条自己的状态；在整个没跟踪 / 被忽略的文件夹里时随那个文件夹。
    pub fn entry_status(&self, path: &Path) -> Option<GitEntryStatus> {
        if let Some(status) = self.entries.get(path) {
            return Some(*status);
        }
        if self.whole_folders.is_empty() {
            return None;
        }
        path.ancestors()
            .skip(1)
            .find_map(|folder| self.whole_folders.get(folder).copied())
    }

    /// 文件夹里最重的改动（不含被忽略的）。
    pub fn folder_tone(&self, path: &Path) -> Option<GitTone> {
        self.folder_tones.get(path).copied()
    }
}

/// 一条记录 → 路径（相对仓库根，整个文件夹带结尾的 `/`）和状态。改名记录后面跟着原来的路径，一并吃掉。
fn parse_record<'a>(
    record: &'a [u8],
    records: &mut impl Iterator<Item = &'a [u8]>,
) -> Option<(&'a [u8], GitEntryStatus)> {
    let (kind, rest) = record.split_first()?;
    let rest = rest.strip_prefix(b" ")?;
    match kind {
        b'?' => Some((rest, GitEntryStatus::Untracked)),
        b'!' => Some((rest, GitEntryStatus::Ignored)),
        // 1 XY sub mH mI mW hH hI path
        b'1' => Some((nth_field_rest(rest, 7)?, changed(rest)?)),
        // 2 XY sub mH mI mW hH hI Xscore path NUL origPath
        b'2' => {
            records.next();
            Some((nth_field_rest(rest, 8)?, changed(rest)?))
        }
        // u XY sub m1 m2 m3 mW h1 h2 h3 path
        b'u' => Some((nth_field_rest(rest, 9)?, GitEntryStatus::Conflicted)),
        _ => None,
    }
}

/// 跳过前 `skipped` 个空格分开的字段，剩下的整段（路径里可以有空格）。
fn nth_field_rest(fields: &[u8], skipped: usize) -> Option<&[u8]> {
    let mut rest = fields;
    for _ in 0..skipped {
        let space = rest.iter().position(|byte| *byte == b' ')?;
        rest = &rest[space + 1..];
    }
    Some(rest)
}

/// `XY`：X 是暂存区比上次提交，Y 是工作区比暂存区，`.` 是没变。
fn changed(fields: &[u8]) -> Option<GitEntryStatus> {
    let [staged, unstaged, ..] = fields else {
        return None;
    };
    let change = match (staged, unstaged) {
        (b'A', _) => GitChange::Added,
        (b'R' | b'C', _) => GitChange::Renamed,
        (b'D', _) | (_, b'D') => GitChange::Deleted,
        _ => GitChange::Modified,
    };
    Some(GitEntryStatus::Changed {
        change,
        fully_staged: *unstaged == b'.',
    })
}

/// 工作树、仓库目录（链接工作树、子模块的在别处，再加它们共用的那个），和用户的全局配置（忽略规则这些）。
fn git_access(work_tree: &GitWorkTree) -> tool_confinement::ToolAccess {
    let mut access = tool_confinement::ToolAccess::reading(&work_tree.root).and_reading(&work_tree.git_dir);
    if let Ok(common) = std::fs::read_to_string(work_tree.git_dir.join("commondir")) {
        access = access.and_reading(work_tree.git_dir.join(common.trim()));
    }
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".config")));
    if let Some(config_home) = config_home {
        access = access.and_reading(config_home.join("git"));
    }
    if let Some(home) = dirs::home_dir() {
        access = access.and_reading(home.join(".gitconfig"));
    }
    access
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitStatusError {
    /// 系统里没有 `git`：之后不必再试。
    GitMissing,
    TimedOut,
    Failed(String),
}

/// 读 `scopes`（工作树里的目录）下面的状态。没跟踪、被忽略的整个文件夹 git 只报一行，不往里走。
pub async fn read_git_status(
    work_tree: &GitWorkTree,
    scopes: &[PathBuf],
    timeout: Duration,
) -> Result<GitStatusSnapshot, GitStatusError> {
    // 浏览到的仓库是不可信的：它的 `.git/config` 能让 `git status` 跑命令（fsmonitor、clean 过滤器）。
    // 经受限启动器起：只读得到这个仓库和用户自己的 git 配置，写不了、连不了网、执行不了仓库里的文件。
    let mut command = tool_confinement::command("git", &git_access(work_tree));
    command
        .arg("--no-optional-locks")
        .args(["-c", "core.fsmonitor=false"])
        .arg("--literal-pathspecs")
        .arg("-C")
        .arg(&work_tree.root)
        .args([
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=normal",
            "--ignored=traditional",
            "--",
        ])
        .args(
            scopes
                .iter()
                .map(|scope| match scope.strip_prefix(&work_tree.root) {
                    Ok(relative) if !relative.as_os_str().is_empty() => relative,
                    _ => Path::new("."),
                }),
        )
        // 继承来的这些会让 git 看别的仓库；也不许它停下来问密码。
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command.spawn().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => GitStatusError::GitMissing,
        _ => GitStatusError::Failed(error.to_string()),
    })?;
    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| GitStatusError::TimedOut)?
        .map_err(|error| GitStatusError::Failed(error.to_string()))?;
    if !output.status.success() {
        return Err(GitStatusError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(GitStatusSnapshot::parse(&work_tree.root, &output.stdout))
}

#[cfg(test)]
#[path = "git_status_tests.rs"]
mod tests;
