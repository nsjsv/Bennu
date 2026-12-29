use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::Path;

use tempfile::tempdir;

use super::permissions::{
    write_file_properties_target_set_permissions, write_permissions_with_enclosed,
};
use super::*;
use crate::model::{
    FilePropertiesPermissionAccess, FilePropertiesPermissionClass, FilePropertiesPermissions,
    PermissionBatchOutcome, PermissionHolders,
};

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("test runtime")
        .block_on(future)
}

#[test]
fn aggregate_properties_combine_top_level_kinds_and_recursive_contents() {
    let temp = tempdir().expect("create temp dir");
    let directory = temp.path().join("directory");
    let child_directory = directory.join("child");
    let nested = child_directory.join("nested.txt");
    let file = temp.path().join("file.txt");
    fs::create_dir(&directory).expect("create directory");
    fs::create_dir(&child_directory).expect("create child directory");
    fs::write(&nested, b"nested").expect("write nested");
    fs::write(&file, b"file").expect("write file");

    let snapshot = block_on(read_aggregate_file_properties(
        &[directory, file],
        CancellationToken::new(),
        |_| {},
    ))
    .expect("aggregate properties");

    assert_eq!(snapshot.target_count, 2);
    assert_eq!(snapshot.file_count, 1);
    assert_eq!(snapshot.directory_count, 1);
    assert_eq!(snapshot.recursive_contents.file_count, 1);
    assert_eq!(snapshot.recursive_contents.directory_count, 1);
    assert!(snapshot.total_size_bytes >= 10);
    assert_eq!(snapshot.common_parent, Some(temp.path().to_path_buf()));
    assert_eq!(snapshot.common_kind, None);
}

#[test]
fn aggregate_properties_honor_cancellation_before_initial_stat() {
    let temp = tempdir().expect("create temp dir");
    let target = temp.path().join("file.txt");
    fs::write(&target, b"file").expect("write file");
    let cancellation = CancellationToken::new();
    cancellation.cancel();

    let error = block_on(read_aggregate_file_properties(
        &[target],
        cancellation,
        |_| {},
    ))
    .expect_err("cancelled aggregate must stop");

    assert_eq!(error, "Canceled");
}

#[test]
fn aggregate_symlink_makes_permissions_read_only() {
    let temp = tempdir().expect("create temp dir");
    let target = temp.path().join("target.txt");
    let link = temp.path().join("target-link");
    fs::write(&target, b"target").expect("write target");
    symlink(&target, &link).expect("create symlink");

    let snapshot = block_on(read_aggregate_file_properties(
        &[target, link],
        CancellationToken::new(),
        |_| {},
    ))
    .expect("aggregate properties");

    assert_eq!(snapshot.permissions, None);
}

/// 几个权限不一样的文件一起改：只动点的那一位，各自别的权限都留着，包括打开窗口以后才改过的。
#[test]
fn files_with_different_permissions_change_only_what_was_clicked() {
    let temp = tempdir().expect("create temp dir");
    let script = temp.path().join("script.sh");
    let secret = temp.path().join("secret.txt");
    for (path, mode) in [(&script, 0o755), (&secret, 0o600)] {
        fs::write(path, b"content").expect("write file");
        set_mode(path, mode);
    }
    let snapshot = block_on(read_aggregate_file_properties(
        &[script.clone(), secret.clone()],
        CancellationToken::new(),
        |_| {},
    ))
    .expect("aggregate properties");
    let permissions = snapshot.permissions.expect("neither is a link");
    let class = FilePropertiesPermissionClass::Group;
    let access = FilePropertiesPermissionAccess::Read;
    assert_eq!(permissions.uniform(), None);
    assert_eq!(permissions.holders(class, access), PermissionHolders::Some);
    set_mode(&secret, 0o400);

    let change = permissions.toggle(class, access);
    let outcome =
        write_file_properties_target_set_permissions(snapshot.permission_baselines, change);

    assert_eq!((outcome.succeeded_count, outcome.failures.len()), (2, 0));
    assert_mode(&script, 0o755);
    assert_mode(&secret, 0o440);
    let after = permissions.changed(change);
    assert_eq!(after.holders(class, access), PermissionHolders::All);
    assert!(!after.toggle(class, access).granted);
}

#[test]
fn target_set_permissions_use_descriptor_even_without_read_permission() {
    let temp = tempdir().expect("create temp dir");
    let file = temp.path().join("file.txt");
    fs::write(&file, b"content").expect("write file");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("remove permissions");
    let baseline = permission_baseline(&file);

    let outcome = write_file_properties_target_set_permissions(vec![baseline], OWNER_MAY_WRITE);

    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.succeeded_count, 1);
    assert_mode(&file, 0o200);
}

#[test]
fn target_set_permissions_reject_path_replacement_before_commit() {
    let temp = tempdir().expect("create temp dir");
    let file = temp.path().join("file.txt");
    let retired = temp.path().join("retired.txt");
    fs::write(&file, b"original").expect("write original");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("set baseline mode");
    let baseline = permission_baseline(&file);
    fs::rename(&file, &retired).expect("retire original");
    fs::write(&file, b"replacement").expect("write replacement");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o400)).expect("set replacement mode");

    let outcome = write_file_properties_target_set_permissions(vec![baseline], OWNER_MAY_WRITE);

    assert_eq!(outcome.succeeded_count, 0);
    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(
        outcome.failures[0].error,
        tr!("Another item has taken its place")
    );
    assert_mode(&file, 0o400);
    assert_mode(&retired, 0o600);
}

const OWNER_MAY_WRITE: PermissionChange = PermissionChange {
    class: FilePropertiesPermissionClass::Owner,
    access: FilePropertiesPermissionAccess::Write,
    granted: true,
};

fn permission_baseline(path: &Path) -> FilePropertiesPermissionBaseline {
    let metadata = fs::symlink_metadata(path).expect("metadata");
    FilePropertiesPermissionBaseline {
        path: path.to_path_buf(),
        identity: metadata_properties_identity(&metadata),
    }
}

/// 文件夹 `root` 里有一个子文件夹，里面一篇文档、一个脚本。
struct Enclosing {
    _temp: tempfile::TempDir,
    root: PathBuf,
    child: PathBuf,
    document: PathBuf,
    script: PathBuf,
}

impl Enclosing {
    fn new() -> Self {
        let temp = tempdir().expect("create temp dir");
        let root = temp.path().join("root");
        let child = root.join("child");
        let (document, script) = (child.join("document.txt"), child.join("script.sh"));
        fs::create_dir_all(&child).expect("create folders");
        for (path, mode) in [(&document, 0o600), (&script, 0o700)] {
            fs::write(path, "content").expect("write file");
            set_mode(path, mode);
        }
        Self {
            _temp: temp,
            root,
            child,
            document,
            script,
        }
    }

    fn apply(&self, mode: u32) -> PermissionBatchOutcome {
        let mut outcome = PermissionBatchOutcome::default();
        let permissions = FilePropertiesPermissions::from_mode(mode);
        write_permissions_with_enclosed(&self.root, permissions, &mut outcome);
        outcome
    }
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set mode");
}

/// 文件夹要能进去才有执行权限；照搬到文件上，每篇文档、每张照片都成了程序。
#[test]
fn only_what_could_already_run_gets_the_folders_execute_permission() {
    let folders = Enclosing::new();

    let outcome = folders.apply(0o2755);

    assert_eq!((outcome.succeeded_count, outcome.failures.len()), (4, 0));
    assert_mode(&folders.root, 0o2755);
    assert_mode(&folders.child, 0o2755);
    assert_mode(&folders.document, 0o644);
    assert_mode(&folders.script, 0o755);
}

#[test]
fn one_item_that_cannot_be_changed_does_not_stop_the_rest() {
    let folders = Enclosing::new();
    // 不让读的文件夹自己改得了，里面列不出来；旁边的照样改。
    let closed = folders.root.join("a closed one");
    fs::create_dir(&closed).expect("create folder");
    set_mode(&closed, 0o000);
    if fs::read_dir(&closed).is_ok() {
        return;
    }

    let outcome = folders.apply(0o300);
    set_mode(&folders.root, 0o700);
    set_mode(&folders.child, 0o700);

    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(outcome.failures[0].path, closed);
    assert_mode(&folders.document, 0o200);
}

/// 收权限时先改里面再改自己，放权限时反过来：哪一边都不会把自己关在门外。
#[test]
fn folders_can_be_closed_and_opened_again_with_everything_inside() {
    let folders = Enclosing::new();

    let closed = folders.apply(0o600);
    let opened = folders.apply(0o750);

    assert!(closed.failures.is_empty(), "{closed:?}");
    assert!(opened.failures.is_empty(), "{opened:?}");
    assert_mode(&folders.root, 0o750);
    assert_mode(&folders.child, 0o750);
    assert_mode(&folders.document, 0o640);
}

#[test]
fn recursive_permissions_skip_symlinks_and_do_not_follow_targets() {
    let folders = Enclosing::new();
    let target = folders._temp.path().join("target.txt");
    fs::write(&target, "target").expect("write target");
    set_mode(&target, 0o600);
    symlink(&target, folders.root.join("target-link")).expect("create symlink");

    let outcome = folders.apply(0o755);

    assert_eq!((outcome.succeeded_count, outcome.failures.len()), (4, 0));
    assert_mode(&target, 0o600);
}

fn assert_mode(path: &Path, expected_mode: u32) {
    let mode = fs::symlink_metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, expected_mode, "unexpected mode for {:?}", path);
}

#[test]
fn a_single_folder_counts_everything_inside_not_only_its_first_level() {
    let temp = tempdir().expect("create temp dir");
    let nested = temp.path().join("child").join("grandchild");
    fs::create_dir_all(&nested).expect("create nested directories");
    fs::write(nested.join("deep.txt"), b"deep").expect("write deep file");
    let request = FilePropertiesRequest {
        targets: crate::model::FilePropertiesTargetSet::single(temp.path().to_path_buf()),
        generation: 1,
    };
    let (mut output, _receiver) = futures::channel::mpsc::channel(64);

    let contents = block_on(load_directory_properties_contents(
        request,
        &CancellationToken::new(),
        &mut output,
    ))
    .expect("directory contents");

    assert_eq!((contents.file_count, contents.directory_count), (1, 2));
    assert!(contents.total_size_bytes >= 4);
}

#[test]
fn a_file_is_read_with_its_type_owner_and_disk_and_the_slow_parts_queued() {
    let temp = tempdir().expect("create temp dir");
    let path = temp.path().join("notes.txt");
    fs::write(&path, b"hello").expect("write file");

    let (snapshot, lookups) = read_file_properties(path.clone()).expect("file properties");

    let FilePropertiesKindDetails::File(file) = &snapshot.details else {
        panic!("a regular file is a file");
    };
    assert_eq!(file.mime_type, "text/plain");
    assert_eq!(file.default_application, FilePropertiesLookup::Pending);
    assert_eq!(file.media_details, None);
    assert_eq!(
        lookups.default_application_for.as_deref(),
        Some("text/plain")
    );
    assert_eq!(lookups.media, None);
    assert!(!lookups.directory_contents);
    let metadata = fs::metadata(&path).expect("stat file");
    assert_eq!(snapshot.owner.user, file_core::user_name(metadata.uid()));
    assert_eq!(snapshot.owner.group, file_core::group_name(metadata.gid()));
    let volume = snapshot.volume.expect("the temp dir is on a mounted disk");
    assert!(temp
        .path()
        .canonicalize()
        .unwrap()
        .starts_with(&volume.mount_point));
}

#[test]
fn media_files_queue_their_details_and_folders_their_contents() {
    let temp = tempdir().expect("create temp dir");
    let picture = temp.path().join("photo.png");
    fs::write(&picture, b"not really a png").expect("write picture");

    let (snapshot, lookups) = read_file_properties(picture).expect("picture properties");
    let FilePropertiesKindDetails::File(file) = &snapshot.details else {
        panic!("a regular file is a file");
    };
    assert_eq!(file.media_details, Some(FilePropertiesLookup::Pending));
    assert!(matches!(
        lookups.media,
        Some(file_core::MediaByName::Image(_))
    ));

    let (snapshot, lookups) =
        read_file_properties(temp.path().to_path_buf()).expect("folder properties");
    assert!(matches!(
        snapshot.details,
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Loading(None))
    ));
    assert!(lookups.directory_contents);
    assert_eq!(lookups.default_application_for, None);
}

#[test]
fn a_link_shows_where_it_points_without_following_it() {
    let temp = tempdir().expect("create temp dir");
    let link = temp.path().join("link");
    symlink("/nonexistent/target", &link).expect("create symlink");

    let (snapshot, lookups) = read_file_properties(link).expect("link properties");

    assert!(matches!(
        &snapshot.details,
        FilePropertiesKindDetails::Symlink(Ok(target)) if target == Path::new("/nonexistent/target")
    ));
    assert_eq!(snapshot.permissions, None);
    assert!(snapshot.volume.is_ok());
    assert_eq!(lookups.default_application_for, None);
}

/// 重读同一个条目：依据没变的慢项沿用、不再读，变了的再读；按了刷新都再读，但先摆着上次的。
#[test]
fn a_reread_keeps_what_did_not_change_and_reads_the_rest_again() {
    let temp = tempdir().expect("create temp dir");
    let picture = temp.path().join("photo.png");
    fs::write(&picture, b"not really a png").expect("write picture");
    let read = || read_file_properties(picture.clone()).expect("picture properties");
    let viewer = FilePropertiesLookup::Ready(Some("Viewer".to_owned()));
    let (mut previous, _) = read();
    let FilePropertiesKindDetails::File(file) = &mut previous.details else {
        panic!("a regular file is a file");
    };
    file.default_application = viewer.clone();
    file.media_details = Some(FilePropertiesLookup::Ready(Vec::new()));
    let reread = |reread| {
        let (mut snapshot, mut lookups) = read();
        keep_previous_slow_properties(&mut snapshot, &mut lookups, &previous, reread);
        let FilePropertiesKindDetails::File(file) = snapshot.details else {
            panic!("a regular file is a file");
        };
        (file, lookups)
    };

    // 只是权限、时间这类变了：类型、大小、修改时间都没变，两项沿用、不再读。
    let (file, lookups) = reread(FilePropertiesReread::Item);
    assert_eq!(file.default_application, viewer);
    assert_eq!(
        file.media_details,
        Some(FilePropertiesLookup::Ready(Vec::new()))
    );
    assert_eq!(lookups.default_application_for, None);
    assert_eq!(lookups.media, None);

    // 按了刷新：先摆着上次的，照样再读。
    let (file, lookups) = reread(FilePropertiesReread::All);
    assert_eq!(file.default_application, viewer);
    assert!(lookups.default_application_for.is_some());
    assert!(lookups.media.is_some());

    // 内容变了：详细信息再读，打开方式只看类型，不用再问。
    fs::write(&picture, b"not really a png, only longer").expect("rewrite picture");
    let (file, lookups) = reread(FilePropertiesReread::Item);
    assert_eq!(file.default_application, viewer);
    assert_eq!(lookups.default_application_for, None);
    assert!(lookups.media.is_some());
}

/// 文件夹：目标本身变了不重量，大小还是上次量的；里面的东西变了重量，量完之前显示上次的。
#[test]
fn a_reread_folder_is_measured_again_only_when_its_contents_changed() {
    let temp = tempdir().expect("create temp dir");
    let (mut previous, _) =
        read_file_properties(temp.path().to_path_buf()).expect("folder properties");
    previous.details = FilePropertiesKindDetails::Directory(
        FilePropertiesDirectoryContentsState::Loaded(FilePropertiesDirectoryContents {
            file_count: 3,
            directory_count: 1,
            total_size_bytes: 100,
            total_disk_size_bytes: 8192,
            unreadable_entries: 0,
        }),
    );
    let reread = |reread| {
        let (mut snapshot, mut lookups) =
            read_file_properties(temp.path().to_path_buf()).expect("folder properties");
        keep_previous_slow_properties(&mut snapshot, &mut lookups, &previous, reread);
        (snapshot, lookups)
    };

    let (snapshot, lookups) = reread(FilePropertiesReread::Item);
    assert!(!lookups.directory_contents);
    assert_eq!(snapshot.size_bytes, 100);
    assert!(matches!(
        snapshot.details,
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Loaded(
            FilePropertiesDirectoryContents { file_count: 3, .. }
        ))
    ));

    let (snapshot, lookups) = reread(FilePropertiesReread::Contents);
    assert!(lookups.directory_contents);
    assert_eq!(snapshot.disk_size_bytes, 8192);
    assert!(matches!(
        snapshot.details,
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Refreshing(
            FilePropertiesDirectoryContents { file_count: 3, .. }
        ))
    ));
}
