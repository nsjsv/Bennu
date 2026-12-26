use std::fs;

use super::*;

/// 看着 `directory`，和 inotify 报给它的那一头。
fn watching(directory: &Path) -> (Seen, mpsc::UnboundedSender<Vec<RawEntryChange>>) {
    let (observer, observed) = mpsc::unbounded_channel();
    (Seen::now(directory, observed).unwrap(), observer)
}

/// 上次列完已经歇够了，再看一眼。
fn look(seen: &mut Seen, directory: &Path) -> Vec<RawEntryChange> {
    if let Some(listing) = &mut seen.listing {
        listing.took = Duration::ZERO;
    }
    seen.look_again(directory)
}

#[test]
fn only_the_names_that_came_or_went_are_reported() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    fs::write(path.join("一直在"), "a").unwrap();
    fs::write(path.join("会没掉"), "a").unwrap();
    let (mut seen, _observer) = watching(path);
    assert_eq!(look(&mut seen, path), []);

    fs::remove_file(path.join("会没掉")).unwrap();
    fs::write(path.join("新来的"), "a").unwrap();

    assert_eq!(
        look(&mut seen, path),
        [
            RawEntryChange::Removed(path.join("会没掉")),
            RawEntryChange::Added(path.join("新来的")),
        ]
    );
    assert_eq!(look(&mut seen, path), []);
}

/// 头一次看之前就变了：不知道原来有什么，只能整个重读。
#[test]
fn a_change_before_the_first_look_asks_for_a_rescan() {
    let folder = tempfile::tempdir().unwrap();
    let (mut seen, _observer) = watching(folder.path());

    fs::write(folder.path().join("新来的"), "a").unwrap();

    assert_eq!(look(&mut seen, folder.path()), [RawEntryChange::Rescan]);
    assert_eq!(look(&mut seen, folder.path()), []);
}

/// 自己放进去、删掉的 inotify 已经报过，不再报一遍。
#[test]
fn what_inotify_reported_is_not_reported_again() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    fs::write(path.join("原名"), "a").unwrap();
    fs::write(path.join("会删"), "a").unwrap();
    let (mut seen, observer) = watching(path);
    assert_eq!(look(&mut seen, path), []);

    fs::rename(path.join("原名"), path.join("新名")).unwrap();
    fs::remove_file(path.join("会删")).unwrap();
    fs::write(path.join("自己放的"), "a").unwrap();
    fs::write(path.join("别处放的"), "a").unwrap();
    observer
        .send(vec![
            RawEntryChange::Renamed(path.join("原名"), path.join("新名")),
            RawEntryChange::Removed(path.join("会删")),
            RawEntryChange::Added(path.join("自己放的")),
        ])
        .unwrap();

    assert_eq!(
        look(&mut seen, path),
        [RawEntryChange::Added(path.join("别处放的"))]
    );
}

/// 时间只记到秒的盘同一秒里又来的、文件夹时间不跟着里面变的盘：时间看着没变，照样找得到。
#[test]
fn a_file_the_folder_time_does_not_tell_of_is_still_found() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let (mut seen, _observer) = watching(path);
    assert_eq!(look(&mut seen, path), []);

    fs::write(path.join("新来的"), "a").unwrap();
    seen.stamp = Some(DirectoryStamp::read(path).unwrap());

    let new = [RawEntryChange::Added(path.join("新来的"))];
    assert_eq!(look(&mut seen, path), new);
}

/// 列一遍很慢的文件夹，刚列完又变了也先歇着；变了这件事不丢，歇够了再报。
#[test]
fn a_slow_folder_rests_before_it_is_listed_again() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path();
    let (mut seen, _observer) = watching(path);
    assert_eq!(look(&mut seen, path), []);
    fs::write(path.join("新来的"), "a").unwrap();

    seen.listing.as_mut().unwrap().took = Duration::from_secs(60);
    assert_eq!(seen.look_again(path), []);

    let new = [RawEntryChange::Added(path.join("新来的"))];
    assert_eq!(look(&mut seen, path), new);
}

/// 断开时要求重读一次（由它说出真正的错误），一直断着不再催；连上了再要求一次。
#[test]
fn a_folder_that_goes_away_asks_for_one_rescan_and_another_when_it_is_back() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("共享");
    fs::create_dir(&path).unwrap();
    let (mut seen, _observer) = watching(&path);
    assert_eq!(look(&mut seen, &path), []);

    fs::remove_dir(&path).unwrap();
    assert_eq!(look(&mut seen, &path), [RawEntryChange::Rescan]);
    assert_eq!(look(&mut seen, &path), []);

    fs::create_dir(&path).unwrap();
    assert_eq!(look(&mut seen, &path), [RawEntryChange::Rescan]);
}
