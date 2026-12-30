use super::*;
use crate::actions::type_filter::TypeFilter;
use crate::actions::{
    ActionDefinition, ActionLibrary, ActionNotice, ActionStep, ActionWatch, PathTemplate,
};
use crate::model::BrowserLocation;
use crate::app::task_driving_tests::drive;

fn rule(folder: &Path) -> ActionDefinition {
    ActionDefinition {
        id: ActionId::from_file_stem("tidy"),
        name: "整理图片".to_owned(),
        file: "/actions/tidy.toml".into(),
        types: TypeFilter::Anything,
        steps: vec![ActionStep::MoveTo(
            PathTemplate::parse("{dir}/整理").unwrap(),
        )],
        notice: ActionNotice::Silent,
        watch: Some(ActionWatch {
            query: "类型:图片".to_owned(),
            folder: folder.to_path_buf(),
        }),
    }
}

fn browser_with_rule(folder: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(std::env::temp_dir());
    browser.system_focused_window = Some(bennu_ui_types::window::Id::unique());
    browser.action_library = ActionLibrary::from_definitions(vec![rule(folder)]);
    browser
}

fn tidy() -> ActionId {
    ActionId::from_file_stem("tidy")
}

fn settled(path: &Path) -> Option<SettledFile> {
    let metadata = std::fs::metadata(path).unwrap();
    Some(SettledFile {
        size: metadata.len(),
        modified: metadata.modified().ok(),
        accessed: metadata.accessed().ok(),
        created: metadata.created().ok(),
        tags: Vec::new(),
    })
}

#[test]
fn the_query_is_matched_by_name_and_type() {
    let file = SettledFile {
        size: 10,
        modified: Some(SystemTime::now()),
        accessed: None,
        created: None,
        tags: Vec::new(),
    };
    assert!(matches_query("类型:图片", Path::new("/w/a.jpg"), &file));
    assert!(!matches_query("类型:图片", Path::new("/w/a.txt"), &file));
    assert!(matches_query("截图", Path::new("/w/截图 2026.png"), &file));
    assert!(!matches_query("截图", Path::new("/w/照片.png"), &file));
    assert!(
        matches_query("", Path::new("/w/anything"), &file),
        "nothing is everything"
    );
    assert!(!matches_query("大小:>1m", Path::new("/w/a.jpg"), &file));
}

#[tokio::test]
async fn a_finished_matching_file_is_handled_once_and_the_result_is_not_handled_again() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().canonicalize().unwrap();
    let mut browser = browser_with_rule(&folder);
    let photo = folder.join("a.jpg");
    std::fs::write(&photo, b"jpeg").unwrap();
    std::fs::write(folder.join("a.txt"), b"text").unwrap();

    let ran = browser.accept_rule_file_settled(tidy(), photo.clone(), settled(&photo));
    drive(&mut browser, ran).await;
    let moved = folder.join("整理/a.jpg");
    assert_eq!(std::fs::read(&moved).unwrap(), b"jpeg");

    // 同一个文件再来一次（比如又改了一下）：不再跑。
    std::fs::write(&photo, b"again").unwrap();
    let again = browser.accept_rule_file_settled(tidy(), photo.clone(), settled(&photo));
    drive(&mut browser, again).await;
    assert!(photo.exists(), "handled once");
    // 跑出来的文件记成处理过。
    assert!(browser.rules.handled.contains_key(&(tidy(), moved)));

    let text = folder.join("a.txt");
    let other = browser.accept_rule_file_settled(tidy(), text.clone(), settled(&text));
    drive(&mut browser, other).await;
    assert!(text.exists(), "not an image");
}

#[tokio::test]
async fn files_that_come_together_are_announced_together() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().canonicalize().unwrap();
    let mut browser = browser_with_rule(&folder);
    let mut arrive = |name: &str| {
        let photo = folder.join(name);
        std::fs::write(&photo, b"jpeg").unwrap();
        browser.accept_rule_file_settled(tidy(), photo.clone(), settled(&photo))
    };
    let (first, second) = (arrive("a.jpg"), arrive("b.jpg"));
    drive(&mut browser, first).await;
    let waiting = &browser.rules.unannounced[&tidy()];
    assert_eq!(waiting.results, [folder.join("整理/a.jpg")]);
    drive(&mut browser, second).await;
    assert!(folder.join("整理/b.jpg").exists());
    assert!(browser.rules.unannounced.is_empty(), "最后一个做完就说");
}

/// 三个文件一起来，规则把它们放进 `{dir}/新/整理`（两级都还没有）。
async fn three_come_together(folder: &Path, step: ActionStep) -> (FileBrowser, [PathBuf; 3]) {
    let mut browser = browser_with_rule(folder);
    let definition = ActionDefinition {
        steps: vec![step],
        ..rule(folder)
    };
    browser.action_library = ActionLibrary::from_definitions(vec![definition]);
    let photos = ["a.jpg", "b.jpg", "c.jpg"].map(|name| folder.join(name));
    let runs = photos.each_ref().map(|photo| {
        std::fs::write(photo, b"jpeg").unwrap();
        browser.accept_rule_file_settled(tidy(), photo.clone(), settled(photo))
    });
    drive(&mut browser, Task::batch(runs)).await;
    (browser, photos)
}

/// 各跑各的，准备时都看见目标文件夹还没有：进的还是同一个。
#[tokio::test]
async fn files_that_come_together_go_into_one_new_folder() {
    let into = || PathTemplate::parse("{dir}/新/整理").unwrap();
    for step in [ActionStep::MoveTo(into()), ActionStep::CopyTo(into())] {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().canonicalize().unwrap();
        let (browser, _) = three_come_together(&folder, step.clone()).await;
        assert_eq!(browser.operation_queue.tasks().len(), 3, "一个文件一条任务");
        let names = |of: &Path| {
            let entries = std::fs::read_dir(of).unwrap();
            let mut names = entries
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        assert_eq!(names(&folder.join("新")), ["整理"], "{step:?}");
        let tidied = names(&folder.join("新/整理"));
        assert_eq!(tidied, ["a.jpg", "b.jpg", "c.jpg"], "{step:?}");
    }
}

/// 谁先建的、谁先做完的都不管：撤到最后一个，新文件夹也没了。
#[tokio::test]
async fn undoing_files_that_came_together_takes_the_new_folder_away() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().canonicalize().unwrap();
    let step = ActionStep::MoveTo(PathTemplate::parse("{dir}/新/整理").unwrap());
    let (mut browser, photos) = three_come_together(&folder, step).await;
    for _ in &photos {
        let undo = browser.undo_file_operation();
        drive(&mut browser, undo).await;
    }
    assert!(photos.iter().all(|photo| photo.exists()));
    assert!(!folder.join("新").exists());
}

#[tokio::test]
async fn a_file_is_handled_only_after_it_stops_changing() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().canonicalize().unwrap();
    let mut browser = browser_with_rule(&folder);
    let writing = folder.join("下载中.png");
    std::fs::write(&writing, b"p").unwrap();
    let appending = writing.clone();
    let writer = std::thread::spawn(move || {
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(250));
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&appending)
                .unwrap();
            std::io::Write::write_all(&mut file, b"more").unwrap();
        }
    });
    drive(&mut browser, settle(tidy(), writing.clone())).await;
    writer.join().unwrap();
    assert_eq!(
        std::fs::read(folder.join("整理/下载中.png")).unwrap().len(),
        1 + 12 * 4,
        "handled once all of it was there"
    );
}

fn change(browser: &mut FileBrowser, folder: &Path, change: ResolvedEntryChange) {
    let changes = DirectoryEntryChanges {
        directory: folder.to_path_buf(),
        changes: vec![change],
    };
    drop(browser.accept_rule_folder_changes(tidy(), changes));
}

#[tokio::test]
async fn a_new_file_with_a_handled_name_is_handled_and_the_same_one_coming_back_is_not() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().canonicalize().unwrap();
    let mut browser = browser_with_rule(&folder);
    let bill = folder.join("账单.jpg");
    let tidied = folder.join("整理/账单.jpg");
    std::fs::write(&bill, b"november").unwrap();
    let ran = browser.accept_rule_file_settled(tidy(), bill.clone(), settled(&bill));
    drive(&mut browser, ran).await;
    assert!(tidied.exists());
    let left = |path: &Path| ResolvedEntryChange::Removed {
        path: path.to_path_buf(),
    };
    change(&mut browser, &folder, left(&bill));

    // 撤销把它放回原处：还是那一份，不能又挪走。
    std::fs::rename(&tidied, &bill).unwrap();
    let undone = browser.accept_rule_file_settled(tidy(), bill.clone(), settled(&bill));
    drive(&mut browser, undone).await;
    assert!(bill.exists(), "undoing a rule sticks");

    // 改个名字也还是那一份。
    let renamed = folder.join("十一月.jpg");
    std::fs::rename(&bill, &renamed).unwrap();
    let entry = file_core::DiscoveredDirectoryEntry::with_complete_filesystem_metadata(
        renamed.clone(),
        "十一月.jpg".into(),
        FileKind::File,
        false,
        &std::fs::metadata(&renamed).unwrap(),
    );
    change(
        &mut browser,
        &folder,
        ResolvedEntryChange::Renamed {
            from: bill.clone(),
            to: entry,
        },
    );
    let again = browser.accept_rule_file_settled(tidy(), renamed.clone(), settled(&renamed));
    drive(&mut browser, again).await;
    assert!(renamed.exists(), "a new name does not make it a new file");

    // 下个月又来一份同名的：是新文件。
    std::fs::write(&bill, b"december's bill").unwrap();
    let next = browser.accept_rule_file_settled(tidy(), bill.clone(), settled(&bill));
    drive(&mut browser, next).await;
    assert_eq!(std::fs::read(&tidied).unwrap(), b"december's bill");
}

#[tokio::test]
async fn what_a_middle_step_leaves_behind_is_not_handled_again() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().canonicalize().unwrap();
    let mut browser = browser_with_rule(&folder);
    let steps = vec![
        ActionStep::CopyTo(PathTemplate::parse("{dir}").unwrap()),
        ActionStep::Compress(file_core::ArchiveFormat::TarGz),
    ];
    let definition = ActionDefinition {
        steps,
        ..rule(&folder)
    };
    browser.action_library = ActionLibrary::from_definitions(vec![definition]);
    let photo = folder.join("a.jpg");
    std::fs::write(&photo, b"jpeg").unwrap();
    let ran = browser.accept_rule_file_settled(tidy(), photo.clone(), settled(&photo));
    drive(&mut browser, ran).await;
    let names = || {
        let entries = std::fs::read_dir(&folder).unwrap();
        entries.map(|entry| entry.unwrap().path()).collect::<Vec<_>>()
    };
    let after_one_run = names();
    assert_eq!(after_one_run.len(), 3, "{after_one_run:?}");

    for made in after_one_run {
        let again = browser.accept_rule_file_settled(tidy(), made.clone(), settled(&made));
        drive(&mut browser, again).await;
    }
    assert_eq!(names().len(), 3, "{:?}", names());
}

#[tokio::test]
async fn a_rule_leaves_what_is_selected_alone() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().canonicalize().unwrap();
    let mut browser = browser_with_rule(&folder);
    browser.tab_mut().location = BrowserLocation::Directory(folder.join("整理"));
    let chosen = folder.join("整理/要删的.jpg");
    std::fs::create_dir(folder.join("整理")).unwrap();
    std::fs::write(&chosen, b"").unwrap();
    browser.tab_mut().selected_paths.extend([chosen.clone()]);
    let photo = folder.join("a.jpg");
    std::fs::write(&photo, b"jpeg").unwrap();
    let ran = browser.accept_rule_file_settled(tidy(), photo.clone(), settled(&photo));
    drive(&mut browser, ran).await;
    let result = folder.join("整理/a.jpg");
    assert!(result.exists());
    let selected = &browser.tab().selected_paths;
    assert!(selected.contains(&chosen) && !selected.contains(&result));
}

#[tokio::test]
async fn a_file_held_open_for_writing_waits_until_it_is_closed() {
    let directory = tempfile::tempdir().unwrap();
    let recording = directory.path().join("录屏.png");
    let writer = std::fs::File::create(&recording).unwrap();
    // 开着、好几秒没写，也没录完。
    let waiting = tokio::spawn(once_settled(recording.clone()));
    tokio::time::sleep(SETTLE * 2 + SETTLE / 2).await;
    assert!(!waiting.is_finished());

    drop(writer);
    assert_eq!(waiting.await.unwrap().unwrap().size, 0);
}

#[test]
fn only_the_process_holding_the_lock_watches_the_folders() {
    let directory = tempfile::tempdir().unwrap();
    let mut browser = browser_with_rule(directory.path());
    let identities = |browser: &FileBrowser| -> Vec<u64> {
        browser
            .rule_watch_subscriptions()
            .into_iter()
            .flat_map(|subscription| subscription.into_streams())
            .map(|(identity, _)| identity)
            .collect()
    };
    let waiting = identities(&browser);
    let lock = SoleProcessLock::for_test(&directory.path().join("rules.lock"));
    drop(browser.accept_rules_turn(Ok(Arc::new(lock))));
    let watching = identities(&browser);
    assert_eq!((waiting.len(), watching.len()), (1, 1));
    assert_ne!(waiting, watching);

    browser.action_library = ActionLibrary::from_definitions(Vec::new());
    assert!(
        identities(&browser).is_empty(),
        "no rules, nothing to wait for"
    );
}

#[test]
fn a_rule_stops_after_too_many_files_in_a_minute() {
    let mut rules = Rules::default();
    let now = Instant::now();
    for _ in 0..MOST_PER_MINUTE {
        assert!(rules.take_turn(&tidy(), now));
    }
    assert!(!rules.take_turn(&tidy(), now));
    assert!(
        rules.take_turn(&tidy(), now + MINUTE),
        "a minute later there is room again"
    );
}
