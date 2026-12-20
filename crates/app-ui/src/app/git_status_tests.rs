use std::fs;
use std::process::Command;

use super::*;
use crate::model::{BrowserLocation};
use crate::app::task_driving_tests::drive;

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
