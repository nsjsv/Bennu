use std::fs;
use std::process::Command;

use futures::StreamExt;

use super::*;
use crate::app::runtime::directory_watch_stream;
use crate::app::task_driving_tests::drive;
use crate::model::{BrowserLocation, FileEntryContentModifier};

fn git(repository: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

async fn browser_showing(directory: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(directory.to_path_buf());
    browser.system_focused_window = Some(bennu_ui_types::window::Id::unique());
    let load = browser.navigate_to(
        directory.to_path_buf(),
        crate::model::NavigationMode::RecordHistory,
    );
    drive(&mut browser, load).await;
    browser
}

fn mark_of(browser: &FileBrowser, path: &Path) -> Option<GitMark> {
    let entry = browser
        .tab()
        .entries
        .iter()
        .find(|entry| entry.path() == path)
        .expect("the entry is listed");
    browser.git_mark(entry)
}

/// 改了没暂存、全暂存、没跟踪、被忽略、文件夹里有改动、没改的，各是各的样子。
fn repository_with_every_kind_of_change() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    for name in ["edited.txt", "staged.txt", "clean.txt", "src/lib.rs"] {
        fs::write(root.join(name), "one").unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);
    fs::write(root.join("edited.txt"), "two").unwrap();
    fs::write(root.join("staged.txt"), "two").unwrap();
    git(&root, &["add", "staged.txt"]);
    fs::write(root.join("new.txt"), "new").unwrap();
    fs::write(root.join("run.log"), "log").unwrap();
    fs::write(root.join("src/lib.rs"), "two").unwrap();
    (directory, root)
}

#[tokio::test]
async fn a_folder_in_a_repository_marks_each_entry_by_its_change() {
    let (_directory, root) = repository_with_every_kind_of_change();

    let browser = browser_showing(&root).await;

    assert_eq!(
        mark_of(&browser, &root.join("edited.txt")),
        Some(GitMark::Letter("M", GitTone::Unstaged))
    );
    assert_eq!(
        mark_of(&browser, &root.join("staged.txt")),
        Some(GitMark::Letter("M", GitTone::Staged))
    );
    assert_eq!(
        mark_of(&browser, &root.join("new.txt")),
        Some(GitMark::Letter("U", GitTone::Untracked))
    );
    assert_eq!(
        mark_of(&browser, &root.join("src")),
        Some(GitMark::Folder(GitTone::Unstaged))
    );
    assert_eq!(mark_of(&browser, &root.join("clean.txt")), None);
    assert_eq!(mark_of(&browser, &root.join("run.log")), None);
    assert_eq!(
        browser.file_entry_content_modifier(&root.join("run.log")),
        FileEntryContentModifier::GitIgnored
    );
    assert_eq!(
        browser.file_entry_content_modifier(&root.join("clean.txt")),
        FileEntryContentModifier::None
    );
}

/// `git add` 写的是仓库目录：它一变就重读，标记变成「已暂存」。
#[tokio::test]
async fn staging_a_file_is_seen_when_the_repository_directory_changes() {
    let (_directory, root) = repository_with_every_kind_of_change();
    let mut browser = browser_showing(&root).await;

    git(&root, &["add", "edited.txt"]);
    let changed = browser.update(Message::GitStatus(GitStatusMessage::GitDirChanged(
        root.clone(),
    )));
    drive(&mut browser, changed).await;

    assert_eq!(
        mark_of(&browser, &root.join("edited.txt")),
        Some(GitMark::Letter("M", GitTone::Staged))
    );
}

/// 被忽略的文件一直在写不让它重读；别的条目变了才重读。
#[tokio::test]
async fn changes_to_ignored_entries_do_not_read_again() {
    let (_directory, root) = repository_with_every_kind_of_change();
    let mut browser = browser_showing(&root).await;
    let changed = |name: &str| DirectoryEntryChanges {
        directory: root.clone(),
        changes: vec![ResolvedEntryChange::Removed {
            path: root.join(name),
        }],
    };
    let stale = |browser: &FileBrowser| browser.git_status.work_trees[&root].stale;

    browser.note_git_directory_changes(&changed("run.log"));
    assert!(!stale(&browser));

    browser.note_git_directory_changes(&changed("clean.txt"));
    assert!(stale(&browser));
}

#[tokio::test]
async fn a_folder_outside_any_repository_reads_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    fs::write(root.join("plain.txt"), "x").unwrap();

    let browser = browser_showing(&root).await;

    assert_eq!(browser.git_status.work_tree_of.get(&root), Some(&None));
    assert!(browser.git_status.work_trees.is_empty());
    assert_eq!(mark_of(&browser, &root.join("plain.txt")), None);
}

/// 正看着的文件夹里 `git init`、改忽略规则、删掉 `.git`：没开「显示隐藏文件」，标记也马上跟上。
#[tokio::test]
async fn a_repository_that_comes_and_goes_in_the_open_folder_is_followed() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let file = root.join("plain.txt");
    fs::write(&file, "x").unwrap();
    let mut browser = browser_showing(&root).await;
    let watched = (root.clone(), false);
    let mut changes = std::pin::pin!(directory_watch_stream(&watched));
    // 文件夹是刚建的：听上以后头一件就是「重读一遍」。
    changes.next().await.unwrap();
    let mut wait_for = async |mark: Option<GitMark>| {
        while mark_of(&browser, &file) != mark {
            let change = tokio::time::timeout(Duration::from_secs(5), changes.next()).await;
            let change = browser.update(change.expect("nothing was reported").unwrap());
            drive(&mut browser, change).await;
        }
    };

    git(&root, &["init", "-q"]);
    wait_for(Some(GitMark::Letter("U", GitTone::Untracked))).await;
    fs::write(root.join(".gitignore"), "*.txt\n").unwrap();
    wait_for(None).await;
    fs::remove_file(root.join(".gitignore")).unwrap();
    wait_for(Some(GitMark::Letter("U", GitTone::Untracked))).await;
    fs::remove_dir_all(root.join(".git")).unwrap();
    wait_for(None).await;
}

/// 在上面哪一级建的仓库没人报：回到窗口时再找一遍。
#[tokio::test]
async fn a_repository_made_further_up_is_found_when_the_window_is_back() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let source = root.join("src");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("lib.rs"), "x").unwrap();
    let mut browser = browser_showing(&source).await;

    git(&root, &["init", "-q"]);
    let back = browser.update(Message::WindowFocused(browser.main_window));
    drive(&mut browser, back).await;

    assert_eq!(
        mark_of(&browser, &source.join("lib.rs")),
        Some(GitMark::Letter("U", GitTone::Untracked))
    );
}

/// 同一仓库里显示着的几个目录合成一次读，范围只留最上面的；别的仓库各读各的。
#[test]
fn folders_shown_in_one_repository_are_read_together() {
    let work_tree = |root: &str| GitWorkTree {
        root: PathBuf::from(root),
        git_dir: PathBuf::from(root).join(".git"),
    };
    let mut state = GitStatusState::default();
    for (directory, root) in [
        ("/repo", Some("/repo")),
        ("/repo/src", Some("/repo")),
        ("/repo/src/deep", Some("/repo")),
        ("/second/docs", Some("/second")),
        ("/second/tests", Some("/second")),
        ("/plain", None),
    ] {
        state.displayed.push(PathBuf::from(directory));
        state
            .work_tree_of
            .insert(PathBuf::from(directory), root.map(work_tree));
    }
    state.displayed.sort();

    state.regroup();

    let scopes = |root: &str| state.work_trees[Path::new(root)].scopes.clone();
    assert_eq!(state.work_trees.len(), 2);
    assert_eq!(scopes("/repo"), [PathBuf::from("/repo")]);
    assert_eq!(
        scopes("/second"),
        [
            PathBuf::from("/second/docs"),
            PathBuf::from("/second/tests")
        ]
    );
}
