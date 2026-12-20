use std::path::Path;

use file_core::EntryMetadata;

use super::*;

fn entry(path: &Path, kind: FileKind, len: u64) -> DirectoryEntry {
    let metadata = EntryMetadata {
        len,
        ..EntryMetadata::default()
    };
    DirectoryEntry::new(path.to_path_buf(), kind, metadata, false)
}

fn file(path: &Path, len: u64) -> DirectoryEntry {
    entry(path, FileKind::File, len)
}

fn folder(path: &Path) -> DirectoryEntry {
    entry(path, FileKind::Directory, 10)
}

fn begun(root: &Path, listing: Vec<DirectoryEntry>, expand_levels: u8) -> FolderPreview {
    let mut preview = FolderPreview::new(root.to_path_buf(), listing, ScanOptions::default());
    drop(preview.begin(1, expand_levels));
    preview
}

fn state<'a>(preview: &'a mut FolderPreview, path: &Path) -> &'a mut FolderState {
    preview.folder_state_mut(path).expect("folder node")
}

fn finished(files: u64, bytes: u64) -> UsageSnapshot {
    UsageSnapshot {
        usage: DirectoryUsage {
            files,
            bytes,
            ..DirectoryUsage::default()
        },
        progress: UsageProgress::Finished,
    }
}

/// 自动展开到设置的层数，再往下的文件夹自己测；同时最多读 4 个，其余排队。
#[test]
fn shallow_folders_expand_in_a_queue_and_deeper_ones_are_measured() {
    let root = Path::new("/root");
    let listing = (0..10)
        .map(|index| folder(&root.join(format!("folder-{index}"))))
        .collect();

    let mut preview = begun(root, listing, 1);

    assert_eq!(preview.reading.len(), LISTINGS_AT_ONCE);
    assert_eq!(preview.waiting.len(), 10 - LISTINGS_AT_ONCE);
    let first = root.join("folder-0");
    assert!(state(&mut preview, &first).expanded);
    assert!(state(&mut preview, &first).measurement.is_none());

    drop(preview.accept_listing(1, first.clone(), Ok(vec![folder(&first.join("deep"))])));

    // 读完一个，补上一个。
    assert_eq!(preview.reading.len(), LISTINGS_AT_ONCE);
    assert_eq!(preview.waiting.len(), 10 - LISTINGS_AT_ONCE - 1);
    let deep = state(&mut preview, &first.join("deep"));
    assert!(!deep.expanded);
    assert!(deep.measurement.is_some());
}

#[test]
fn without_auto_expansion_every_folder_measures_itself() {
    let root = Path::new("/root");
    let mut preview = begun(
        root,
        vec![folder(&root.join("a")), file(&root.join("b"), 3)],
        0,
    );

    assert!(preview.reading.is_empty());
    assert!(!state(&mut preview, &root.join("a")).expanded);
    assert!(state(&mut preview, &root.join("a")).measurement.is_some());
    assert!(preview.is_measuring());
}

/// 第一次列出内容时自己的测量停掉（孩子各自测，同一棵子树不走两遍）；已经算完的
/// 留着，孩子没算完前先显示它。
#[test]
fn listing_a_folder_stops_its_own_measurement_but_keeps_a_finished_one() {
    let root = Path::new("/root");
    let running = root.join("running");
    let done = root.join("done");
    let mut preview = begun(root, vec![folder(&running), folder(&done)], 0);
    {
        let done_state = state(&mut preview, &done);
        done_state.measurement = None;
        done_state.measured = Some(finished(9, 900));
    }

    drop(preview.toggle(&running));
    drop(preview.toggle(&done));
    drop(preview.accept_listing(1, running.clone(), Ok(vec![folder(&running.join("x"))])));
    drop(preview.accept_listing(1, done.clone(), Ok(vec![folder(&done.join("y"))])));

    let running_state = state(&mut preview, &running);
    assert!(running_state.measurement.is_none());
    assert!(!running_state.usage.settled);
    let done_state = state(&mut preview, &done);
    assert!(done_state.usage.settled);
    assert_eq!(done_state.usage.usage.bytes, 900);
}

#[test]
fn replies_from_an_older_session_are_ignored() {
    let root = Path::new("/root");
    let src = root.join("src");
    let mut preview = begun(root, vec![folder(&src)], 1);

    drop(preview.accept_listing(0, src.clone(), Ok(vec![file(&src.join("a"), 1)])));
    drop(preview.directory_changed(0, root.to_path_buf()));

    assert!(matches!(
        state(&mut preview, &src).listing,
        FolderListing::Waiting
    ));
    assert!(!preview.waiting.contains(&root.to_path_buf()));
}

/// 隐藏文件没显示时，测量也不算隐藏的，和看得见的对得上。
#[tokio::test]
async fn measurements_follow_the_hidden_files_setting() {
    let directory = tempfile::tempdir().unwrap();
    let sub = directory.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("seen"), b"12").unwrap();
    std::fs::write(sub.join(".unseen"), b"3456").unwrap();
    let listing = vec![folder(&sub)];

    for (include_hidden, expected_files) in [(false, 1), (true, 2)] {
        let options = ScanOptions {
            include_hidden,
            ..ScanOptions::default()
        };
        let mut preview =
            FolderPreview::new(directory.path().to_path_buf(), listing.clone(), options);
        drop(preview.begin(1, 0));
        let measurement = state(&mut preview, &sub)
            .measurement
            .clone()
            .expect("measurement");
        measurement.finished().await;
        preview.poll_measurements();

        let usage = state(&mut preview, &sub).usage;
        assert!(usage.settled);
        assert_eq!(
            usage.usage.files, expected_files,
            "include_hidden={include_hidden}"
        );
        assert!(!preview.is_measuring());
    }
}
