use super::*;

#[tokio::test]
async fn directory_watcher_coalesces_creates_into_added_entries() {
    let dir = tempdir().unwrap();
    let mut watcher = watch_directory(dir.path(), std::time::Duration::from_millis(40)).await;

    fs::write(dir.path().join("one"), b"1").unwrap();
    fs::write(dir.path().join("two"), b"2").unwrap();

    let change = tokio::time::timeout(std::time::Duration::from_secs(2), watcher.recv())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(change.directory, dir.path());
    let mut added_paths = change
        .changes
        .iter()
        .filter_map(|change| match change {
            ResolvedEntryChange::Added(entry) => Some(entry.path().to_path_buf()),
            _ => None,
        })
        .collect::<Vec<_>>();
    added_paths.sort();
    assert_eq!(
        added_paths,
        vec![dir.path().join("one"), dir.path().join("two")]
    );
}

#[tokio::test]
async fn directory_watcher_reports_rename_with_old_and_new_paths() {
    let dir = tempdir().unwrap();
    let mut watcher = watch_directory(dir.path(), std::time::Duration::from_millis(40)).await;

    let source = dir.path().join("before.txt");
    let target = dir.path().join("after.txt");
    fs::write(&source, b"content").unwrap();
    // 等首个创建窗口独立结算，避免与 rename 事件合并干扰断言。
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), watcher.recv()).await;
    fs::rename(&source, &target).unwrap();

    let change = tokio::time::timeout(std::time::Duration::from_secs(2), watcher.recv())
        .await
        .unwrap()
        .unwrap();

    let renamed = change
        .changes
        .iter()
        .find_map(|change| match change {
            ResolvedEntryChange::Renamed { from, to } => Some((from.clone(), to.clone())),
            _ => None,
        })
        .expect("rename should surface as a single Renamed change");
    assert_eq!(renamed.0, source);
    assert_eq!(renamed.1.path(), target);
    assert_eq!(fs::read(renamed.1.path()).unwrap(), b"content");
}

/// 建了又删的也说一声没了：中间正好有人读过一遍目录的话它已经在列表里，不说就一直留着。
#[tokio::test]
async fn a_file_that_came_and_went_is_reported_gone() {
    let dir = tempdir().unwrap();
    let mut watcher = watch_directory(dir.path(), std::time::Duration::from_millis(40)).await;

    let path = dir.path().join("ephemeral.txt");
    fs::write(&path, b"temporary").unwrap();
    fs::remove_file(&path).unwrap();

    let change = tokio::time::timeout(std::time::Duration::from_secs(2), watcher.recv())
        .await
        .unwrap()
        .unwrap();

    assert!(
        matches!(
            change.changes.as_slice(),
            [ResolvedEntryChange::Removed { path: gone }] if *gone == path
        ),
        "{:?}",
        change.changes
    );
}

/// 往目录里一下子涌进几千个文件（复制一批进来）：逐项报，每个路径一窗里只报一次，不改成整目录
/// 重读——重读要把没变的也全看一遍，一直写的时候每一窗都重读，越写越慢。
#[tokio::test]
async fn a_burst_of_new_files_is_reported_entry_by_entry() {
    let dir = tempdir().unwrap();
    let mut watcher = watch_directory(dir.path(), std::time::Duration::from_millis(400)).await;

    for index in 0..3000 {
        fs::write(dir.path().join(format!("bulk-{index}")), b"x").unwrap();
    }

    let mut reported = std::collections::HashSet::new();
    while reported.len() < 3000 {
        let window = tokio::time::timeout(std::time::Duration::from_secs(5), watcher.recv())
            .await
            .expect("every new file is reported")
            .unwrap();
        let mut in_window = std::collections::HashSet::new();
        for change in window.changes {
            let path = match change {
                ResolvedEntryChange::Added(entry) | ResolvedEntryChange::ContentChanged(entry) => {
                    entry.path().to_path_buf()
                }
                other => panic!("only new files were written, got {other:?}"),
            };
            assert!(
                in_window.insert(path.clone()),
                "{} twice in one window",
                path.display()
            );
            reported.insert(path);
        }
    }
}

/// 复制先写 `.名字.part`、写完补权限再改成正式名：一窗里只报从临时名改成正式名这一项，临时名的新建、
/// 写都不另报。
#[tokio::test]
async fn a_file_written_under_a_temporary_name_arrives_as_one_change() {
    let dir = tempdir().unwrap();
    let mut watcher = watch_directory(dir.path(), std::time::Duration::from_millis(200)).await;

    let part = dir.path().join(".photo.jpg.part");
    let done = dir.path().join("photo.jpg");
    fs::write(&part, b"data").unwrap();
    let mut permissions = fs::metadata(&part).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&part, permissions).unwrap();
    fs::rename(&part, &done).unwrap();

    let window = tokio::time::timeout(std::time::Duration::from_secs(2), watcher.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(
            window.changes.as_slice(),
            [ResolvedEntryChange::Renamed { from, to }] if *from == part && to.path() == done
        ),
        "{:?}",
        window.changes
    );
}

/// 一个文件一窗里被写了很多次：只报一次内容变了。
#[tokio::test]
async fn many_writes_to_one_file_in_a_window_are_reported_once() {
    use std::io::Write;
    let dir = tempdir().unwrap();
    let log = dir.path().join("app.log");
    fs::write(&log, b"").unwrap();
    let mut watcher = watch_directory(dir.path(), std::time::Duration::from_millis(200)).await;

    let mut file = fs::OpenOptions::new().append(true).open(&log).unwrap();
    for line in 0..50 {
        writeln!(file, "line {line}").unwrap();
    }

    let window = tokio::time::timeout(std::time::Duration::from_secs(2), watcher.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(
            window.changes.as_slice(),
            [ResolvedEntryChange::ContentChanged(entry)] if entry.path() == log
        ),
        "{:?}",
        window.changes
    );
}

/// 监听再多目录也只有一个 inotify 线程：每个目录一个线程、一个实例时，开几个窗口就把用户的 inotify
/// 实例（默认 128 个）用完。
#[tokio::test]
async fn many_watched_folders_share_one_inotify_thread() {
    let dir = tempdir().unwrap();
    let mut watchers = Vec::new();
    for index in 0..6 {
        let folder = dir.path().join(format!("folder-{index}"));
        fs::create_dir(&folder).unwrap();
        watchers.push(watch_directory(&folder, std::time::Duration::from_millis(40)).await);
    }

    let inotify_threads = fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|task| fs::read_to_string(task.unwrap().path().join("comm")).ok())
        .filter(|name| name.starts_with("notify-rs inoti"))
        .count();
    assert_eq!(inotify_threads, 1);
}

/// 同一个目录两处在听：一处不听了，另一处照样收到。
#[tokio::test]
async fn a_folder_watched_twice_keeps_reporting_after_one_watcher_stops() {
    let dir = tempdir().unwrap();
    let first = watch_directory(dir.path(), std::time::Duration::from_millis(40)).await;
    let mut second = watch_directory(dir.path(), std::time::Duration::from_millis(40)).await;
    drop(first);

    fs::write(dir.path().join("new.txt"), b"x").unwrap();

    let change = tokio::time::timeout(std::time::Duration::from_secs(2), second.recv())
        .await
        .expect("the remaining watcher still hears the folder")
        .unwrap();
    assert!(change
        .changes
        .iter()
        .any(|change| matches!(change, ResolvedEntryChange::Added(entry) if entry.path() == dir.path().join("new.txt"))));
}

/// 从一个在听的目录挪到另一个在听的目录：这边是拿走，那边是放进，不会把别的目录的条目放进来。
#[tokio::test]
async fn moving_between_watched_folders_removes_here_and_adds_there() {
    let dir = tempdir().unwrap();
    let (here, there) = (dir.path().join("here"), dir.path().join("there"));
    fs::create_dir(&here).unwrap();
    fs::create_dir(&there).unwrap();
    fs::write(here.join("moved.txt"), b"x").unwrap();
    let mut from = watch_directory(&here, std::time::Duration::from_millis(40)).await;
    let mut to = watch_directory(&there, std::time::Duration::from_millis(40)).await;

    fs::rename(here.join("moved.txt"), there.join("moved.txt")).unwrap();

    let left = tokio::time::timeout(std::time::Duration::from_secs(2), from.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(left.changes.as_slice(), [ResolvedEntryChange::Removed { path }] if *path == here.join("moved.txt")),
        "{:?}",
        left.changes
    );
    let arrived = tokio::time::timeout(std::time::Duration::from_secs(2), to.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(arrived.changes.as_slice(), [ResolvedEntryChange::Added(entry)] if entry.path() == there.join("moved.txt")),
        "{:?}",
        arrived.changes
    );
}

async fn next_changes(watcher: &mut DirectoryWatcher) -> Vec<ResolvedEntryChange> {
    tokio::time::timeout(std::time::Duration::from_secs(4), watcher.recv())
        .await
        .expect("the folder is still followed")
        .unwrap()
        .changes
}

/// 正看着的文件夹让 `replace` 换成了另一个：先要求重读，后来放进去的照样报。
async fn assert_followed_after(replace: impl AsyncFnOnce(&Path)) {
    let dir = tempdir().unwrap();
    let watched = dir.path().join("build");
    fs::create_dir(&watched).unwrap();
    let mut watcher = watch_directory(&watched, std::time::Duration::from_millis(20)).await;

    replace(&watched).await;
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::RescanRequired]),
        "{changes:?}"
    );

    let added = watched.join("new.txt");
    fs::write(&added, b"new").unwrap();
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::Added(entry)] if entry.path() == added),
        "{changes:?}"
    );
}

/// 分栏、展开着的文件夹、文件夹树里，上级也在听：挪走又挪回来以后照样听得到它里面的。
#[tokio::test]
async fn a_folder_moved_away_and_back_is_still_followed_while_its_parent_is_watched_too() {
    let mut above = None;
    assert_followed_after(async |watched: &Path| {
        let parent = watched.parent().unwrap();
        above = Some(watch_directory(parent, std::time::Duration::from_millis(20)).await);
        let aside = watched.with_extension("aside");
        fs::rename(watched, &aside).unwrap();
        fs::rename(&aside, watched).unwrap();
    })
    .await;
}

/// 分栏里一层层都在听：上面一层挪走又挪回来，下面几层也照样听得到。
#[tokio::test]
async fn what_is_below_a_folder_moved_away_and_back_is_still_followed() {
    let dir = tempdir().unwrap();
    let outer = dir.path().join("outer");
    let inner = outer.join("inner");
    fs::create_dir_all(&inner).unwrap();
    let watch =
        async |folder: &Path| watch_directory(folder, std::time::Duration::from_millis(20)).await;
    let _above = watch(dir.path()).await;
    let _outer = watch(&outer).await;
    let mut below = watch(&inner).await;

    let aside = dir.path().join("aside");
    fs::rename(&outer, &aside).unwrap();
    fs::rename(&aside, &outer).unwrap();
    let changes = next_changes(&mut below).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::RescanRequired]),
        "{changes:?}"
    );

    fs::write(inner.join("new.txt"), b"new").unwrap();
    let changes = next_changes(&mut below).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::Added(_)]),
        "{changes:?}"
    );
}

/// 清理再编译、换成新的一份：不用离开再进来。
#[tokio::test]
async fn a_folder_deleted_and_created_again_is_still_followed() {
    assert_followed_after(async |watched: &Path| {
        fs::remove_dir(watched).unwrap();
        fs::create_dir(watched).unwrap();
    })
    .await;
}

/// 挪走的那个里面再变，不当成这里的。
#[tokio::test]
async fn a_folder_swapped_for_another_is_followed_instead_of_the_old_one() {
    assert_followed_after(async |watched: &Path| {
        fs::rename(watched, watched.with_extension("old")).unwrap();
        fs::create_dir(watched).unwrap();
    })
    .await;
}

/// 开始听的时候还没有（刚让人挪走，插上才有的盘）：等它来了要求重读一次，之后照常听。
#[tokio::test]
async fn a_folder_that_is_not_there_yet_is_followed_once_it_comes() {
    let dir = tempdir().unwrap();
    let watched = dir.path().join("later");
    let mut watcher = watch_directory(&watched, std::time::Duration::from_millis(20)).await;

    fs::create_dir(&watched).unwrap();
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::RescanRequired]),
        "{changes:?}"
    );

    fs::write(watched.join("new.txt"), b"new").unwrap();
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::Added(_)]),
        "{changes:?}"
    );
}

/// 没了一会儿才回来：没了要求重读一次，回来了再要求一次。
#[tokio::test]
async fn a_folder_that_comes_back_later_is_followed_again() {
    let dir = tempdir().unwrap();
    let watched = dir.path().join("build");
    fs::create_dir(&watched).unwrap();
    let mut watcher = watch_directory(&watched, std::time::Duration::from_millis(20)).await;

    fs::remove_dir(&watched).unwrap();
    let gone = next_changes(&mut watcher).await;
    fs::create_dir(&watched).unwrap();
    let back = next_changes(&mut watcher).await;
    for changes in [gone, back] {
        assert!(
            matches!(changes.as_slice(), [ResolvedEntryChange::RescanRequired]),
            "{changes:?}"
        );
    }

    fs::write(watched.join("new.txt"), b"new").unwrap();
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::Added(_)]),
        "{changes:?}"
    );
}

/// 只听着最里面那个时，`change` 动了它的上级：马上要求重读。
async fn assert_told_of(
    open: impl FnOnce(&Path) -> std::path::PathBuf,
    change: impl FnOnce(&Path),
) -> (tempfile::TempDir, DirectoryWatcher) {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("outer/middle/inner")).unwrap();
    let opened = open(dir.path());
    let mut watcher = watch_directory(&opened, std::time::Duration::from_millis(20)).await;

    change(dir.path());
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::RescanRequired]),
        "{changes:?}"
    );
    (dir, watcher)
}

/// 别的程序挪走了上级，没有别处在听那几级：马上知道，挪回来接着听（B-109）。
#[tokio::test]
async fn a_folder_whose_ancestor_is_moved_away_asks_for_a_rescan_and_is_followed_once_back() {
    let inner = |root: &Path| root.join("outer/middle/inner");
    let (dir, mut watcher) = assert_told_of(inner, |root| {
        fs::rename(root.join("outer"), root.join("aside")).unwrap();
    })
    .await;

    fs::rename(dir.path().join("aside"), dir.path().join("outer")).unwrap();
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::RescanRequired]),
        "{changes:?}"
    );

    let added = inner(dir.path()).join("new.txt");
    fs::write(&added, b"new").unwrap();
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::Added(entry)] if entry.path() == added),
        "{changes:?}"
    );
}

/// 上级换成了另一份（里面也有同名的）：接着听新的那份。
#[tokio::test]
async fn a_folder_whose_ancestor_is_swapped_is_followed_in_the_new_one() {
    let inner = |root: &Path| root.join("outer/middle/inner");
    let (dir, mut watcher) = assert_told_of(inner, |root| {
        fs::rename(root.join("outer"), root.join("old")).unwrap();
        fs::create_dir_all(inner(root)).unwrap();
    })
    .await;

    let added = inner(dir.path()).join("new.txt");
    fs::write(&added, b"new").unwrap();
    let changes = next_changes(&mut watcher).await;
    assert!(
        matches!(changes.as_slice(), [ResolvedEntryChange::Added(entry)] if entry.path() == added),
        "{changes:?}"
    );
}

/// 经符号链接打开的：链接指到别处了、它指到的那边的上级挪走了，都知道。
#[tokio::test]
async fn a_folder_opened_through_a_link_hears_of_the_link_and_of_where_it_leads() {
    let linked = |root: &Path| {
        std::os::unix::fs::symlink(root.join("outer/middle"), root.join("link")).unwrap();
        root.join("link/inner")
    };
    assert_told_of(linked, |root| {
        fs::remove_file(root.join("link")).unwrap();
    })
    .await;
    assert_told_of(linked, |root| {
        fs::rename(root.join("outer"), root.join("aside")).unwrap();
    })
    .await;
}

/// 上级里别的东西怎么变都不关它的事：不然家目录、`/tmp` 里一有动静就重读。
#[tokio::test]
async fn what_else_happens_in_the_ancestors_is_not_reported() {
    let dir = tempdir().unwrap();
    let inner = dir.path().join("outer/inner");
    fs::create_dir_all(&inner).unwrap();
    let mut watcher = watch_directory(&inner, std::time::Duration::from_millis(20)).await;

    for above in [dir.path().to_path_buf(), dir.path().join("outer")] {
        fs::write(above.join("beside.txt"), b"x").unwrap();
        fs::rename(above.join("beside.txt"), above.join("renamed.txt")).unwrap();
        fs::remove_file(above.join("renamed.txt")).unwrap();
        fs::set_permissions(&above, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    }

    let heard = tokio::time::timeout(std::time::Duration::from_millis(300), watcher.recv()).await;
    assert!(heard.is_err(), "{heard:?}");
}
