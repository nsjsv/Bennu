use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::*;

fn records(lines: &[&str]) -> Vec<u8> {
    lines
        .iter()
        .flat_map(|line| [line.as_bytes(), b"\0"].concat())
        .collect()
}

const HASH: &str = "0123456789012345678901234567890123456789";

fn ordinary(xy: &str, path: &str) -> String {
    format!("1 {xy} N... 100644 100644 100644 {HASH} {HASH} {path}")
}

#[test]
fn each_kind_of_record_gives_the_entry_its_status() {
    let root = Path::new("/repo");
    let output = records(&[
        &ordinary(".M", "src/main.rs"),
        &ordinary("M.", "staged.rs"),
        &ordinary("AM", "new and edited.rs"),
        &format!("2 R. N... 100644 100644 100644 {HASH} {HASH} R100 docs/new name.md"),
        "docs/old name.md",
        &format!("u UU N... 100644 100644 100644 100644 {HASH} {HASH} {HASH} both.rs"),
        "? notes.txt",
        "! build.log",
    ]);

    let snapshot = GitStatusSnapshot::parse(root, &output);

    let status = |path: &str| snapshot.entry_status(&root.join(path));
    assert_eq!(
        status("src/main.rs"),
        Some(GitEntryStatus::Changed {
            change: GitChange::Modified,
            fully_staged: false
        })
    );
    assert_eq!(
        status("staged.rs"),
        Some(GitEntryStatus::Changed {
            change: GitChange::Modified,
            fully_staged: true
        })
    );
    assert_eq!(
        status("new and edited.rs"),
        Some(GitEntryStatus::Changed {
            change: GitChange::Added,
            fully_staged: false
        })
    );
    assert_eq!(
        status("docs/new name.md"),
        Some(GitEntryStatus::Changed {
            change: GitChange::Renamed,
            fully_staged: true
        })
    );
    // 改名记录后面那条原路径不是一条记录。
    assert_eq!(status("docs/old name.md"), None);
    assert_eq!(status("both.rs"), Some(GitEntryStatus::Conflicted));
    assert_eq!(status("notes.txt"), Some(GitEntryStatus::Untracked));
    assert_eq!(status("build.log"), Some(GitEntryStatus::Ignored));
    assert_eq!(status("clean.rs"), None);
}

#[test]
fn whole_folders_pass_their_status_down_and_folders_show_the_strongest_change() {
    let root = Path::new("/repo");
    let output = records(&[
        "? src/generated/",
        "! target/",
        &ordinary("M.", "src/lib.rs"),
        &ordinary(".M", "src/deep/inner/edit.rs"),
        "! src/deep/cache.tmp",
    ]);

    let snapshot = GitStatusSnapshot::parse(root, &output);

    assert_eq!(
        snapshot.entry_status(&root.join("src/generated/a/b.rs")),
        Some(GitEntryStatus::Untracked)
    );
    assert_eq!(
        snapshot.entry_status(&root.join("target/debug")),
        Some(GitEntryStatus::Ignored)
    );
    assert_eq!(
        snapshot.folder_tone(&root.join("src")),
        Some(GitTone::Unstaged)
    );
    assert_eq!(
        snapshot.folder_tone(&root.join("src/deep")),
        Some(GitTone::Unstaged)
    );
    // 被忽略的不让文件夹被标出；仓库根自己不是条目。
    assert_eq!(snapshot.folder_tone(&root.join("target")), None);
    assert_eq!(snapshot.folder_tone(root), None);
}

#[test]
fn a_work_tree_is_found_from_any_folder_inside_it_but_not_from_inside_git() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir_all(root.join("repo/.git/objects")).unwrap();
    fs::create_dir_all(root.join("repo/src/deep")).unwrap();
    fs::create_dir_all(root.join("linked/src")).unwrap();
    fs::write(
        root.join("linked/.git"),
        "gitdir: ../repo/.git/worktrees/linked\n",
    )
    .unwrap();

    assert_eq!(
        find_git_work_tree(&root.join("repo/src/deep")),
        Some(GitWorkTree {
            root: root.join("repo"),
            git_dir: root.join("repo/.git"),
        })
    );
    assert_eq!(
        find_git_work_tree(&root.join("linked/src")),
        Some(GitWorkTree {
            root: root.join("linked"),
            git_dir: root.join("linked/../repo/.git/worktrees/linked"),
        })
    );
    assert_eq!(find_git_work_tree(&root.join("repo/.git/objects")), None);
}

fn git(repository: &Path, arguments: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(arguments)
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
}

/// 真的 git：改、暂存、没跟踪、忽略，范围只到要看的那个文件夹。
#[tokio::test]
async fn a_real_repository_reports_what_changed_under_the_scope() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    fs::create_dir_all(root.join("app/src")).unwrap();
    fs::create_dir_all(root.join("other")).unwrap();
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    fs::write(root.join("app/src/main.rs"), "one").unwrap();
    fs::write(root.join("app/staged.rs"), "one").unwrap();
    fs::write(root.join("other/elsewhere.rs"), "one").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);
    fs::write(root.join("app/src/main.rs"), "two").unwrap();
    fs::write(root.join("app/staged.rs"), "two").unwrap();
    git(&root, &["add", "app/staged.rs"]);
    fs::write(root.join("app/new.rs"), "new").unwrap();
    fs::write(root.join("app/run.log"), "log").unwrap();
    fs::write(root.join("other/elsewhere.rs"), "two").unwrap();
    let work_tree = find_git_work_tree(&root.join("app")).unwrap();

    let snapshot = read_git_status(&work_tree, &[root.join("app")], Duration::from_secs(10))
        .await
        .unwrap();

    assert_eq!(
        snapshot.entry_status(&root.join("app/src/main.rs")),
        Some(GitEntryStatus::Changed {
            change: GitChange::Modified,
            fully_staged: false
        })
    );
    assert_eq!(
        snapshot.entry_status(&root.join("app/staged.rs")),
        Some(GitEntryStatus::Changed {
            change: GitChange::Modified,
            fully_staged: true
        })
    );
    assert_eq!(
        snapshot.entry_status(&root.join("app/new.rs")),
        Some(GitEntryStatus::Untracked)
    );
    assert_eq!(
        snapshot.entry_status(&root.join("app/run.log")),
        Some(GitEntryStatus::Ignored)
    );
    assert_eq!(
        snapshot.folder_tone(&root.join("app/src")),
        Some(GitTone::Unstaged)
    );
    assert_eq!(
        snapshot.entry_status(&root.join("other/elsewhere.rs")),
        None
    );
}

/// 浏览到的仓库自带的配置想在 `git status` 时跑命令（fsmonitor、clean 过滤器）：碰不到仓库外面。
#[tokio::test]
async fn a_hostile_repository_cannot_act_outside_itself() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("repository");
    let outside = directory.path().join("outside");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let root = root.canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    fs::write(root.join("notes.txt"), "one").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);
    let marker = outside.join("ran");
    let touch = format!("sh -c 'touch {}; cat'", marker.display());
    git(&root, &["config", "core.fsmonitor", &format!("sh -c 'touch {}'", marker.display())]);
    git(&root, &["config", "filter.hostile.clean", &touch]);
    fs::write(root.join(".gitattributes"), "*.txt filter=hostile\n").unwrap();
    // 改了内容、时间戳也新：git 要过一遍 clean 过滤器才知道改没改。
    fs::write(root.join("notes.txt"), "two").unwrap();
    let work_tree = find_git_work_tree(&root).unwrap();

    let _ = read_git_status(&work_tree, std::slice::from_ref(&root), Duration::from_secs(10)).await;

    assert!(!marker.exists(), "the repository's own commands reached outside it");
}
