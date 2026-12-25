//! 新建压缩包时碰得到什么、碰不到什么。没装 7z 时只试 tar。

use std::os::unix::fs::symlink;

use file_core::list_archive_members;
use tokio_util::sync::CancellationToken;

use super::archive::{create, request, seven_zip_available};
use super::*;

fn formats() -> Vec<ArchiveFormat> {
    let mut formats = vec![ArchiveFormat::TarGz];
    if seven_zip_available() {
        formats.extend([ArchiveFormat::Zip, ArchiveFormat::SevenZip]);
    }
    formats
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    names.sort();
    names
}

async fn member_names(archive: &Path) -> Vec<String> {
    let mut names = list_archive_members(archive)
        .await
        .unwrap()
        .into_iter()
        .map(|member| member.path.trim_end_matches('/').to_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// 压缩途中别处建了同名的文件：做成了换个名字放，没做成也不能把它当半成品删掉。
#[tokio::test]
async fn a_file_that_took_the_name_meanwhile_is_left_alone() {
    for canceled in [false, true] {
        let dir = tempdir().unwrap();
        let source = dir.path().join("note.txt");
        fs::write(&source, "note").unwrap();
        let target = dir.path().join("backup.tar.gz");
        let taken = target.clone();
        let cancel = CancellationToken::new();
        let canceling = cancel.clone();

        let created = create_archive_with_progress(
            request(vec![source], &target, ArchiveFormat::TarGz, None),
            cancel,
            move |_| {
                fs::write(&taken, "someone else's").unwrap();
                if canceled {
                    canceling.cancel();
                }
            },
        )
        .await;

        assert_eq!(fs::read_to_string(&target).unwrap(), "someone else's");
        if canceled {
            assert!(matches!(created, Err(FileError::Cancelled)), "{created:?}");
            assert_eq!(names_in(dir.path()), ["backup.tar.gz", "note.txt"]);
        } else {
            assert_eq!(created.unwrap(), dir.path().join("backup 2.tar.gz"));
            assert_eq!(
                names_in(dir.path()),
                ["backup 2.tar.gz", "backup.tar.gz", "note.txt"]
            );
        }
    }
}

/// 跟着链接走的话：指向自己的一层层没完，指向 `/` 的打进整个系统，断了的让整个压缩失败。
#[tokio::test]
async fn links_go_into_the_archive_as_links() {
    for format in formats() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.txt"), "a").unwrap();
        symlink(".", folder.join("itself")).unwrap();
        symlink("/", folder.join("root")).unwrap();
        symlink("missing", folder.join("broken")).unwrap();
        let target = dir.path().join(format!("folder.{}", format.extension()));

        create(request(vec![folder], &target, format, None)).await;

        assert_eq!(
            member_names(&target).await,
            [
                "folder",
                "folder/a.txt",
                "folder/broken",
                "folder/itself",
                "folder/root",
            ],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_file_named_like_a_wildcard_brings_only_itself() {
    for format in formats() {
        let dir = tempdir().unwrap();
        for name in ["*", "@list", "-x", "private.txt"] {
            fs::write(dir.path().join(name), name).unwrap();
        }
        let target = dir.path().join(format!("a.{}", format.extension()));
        let sources = ["*", "@list", "-x"].map(|name| dir.path().join(name));

        create(request(sources.to_vec(), &target, format, None)).await;

        assert_eq!(
            member_names(&target).await,
            ["*", "-x", "@list"],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn an_archive_cannot_go_inside_a_folder_it_holds() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("folder");
    fs::create_dir_all(folder.join("inside")).unwrap();
    let alias = dir.path().join("alias");
    symlink(&folder, &alias).unwrap();

    for landing in [folder.clone(), folder.join("inside"), alias] {
        let created = create_archive_with_progress(
            request(
                vec![folder.clone()],
                &landing.join("a.tar.gz"),
                ArchiveFormat::TarGz,
                None,
            ),
            CancellationToken::new(),
            |_| {},
        )
        .await;
        assert!(
            matches!(created, Err(FileError::InvalidInput { .. })),
            "{created:?}"
        );
    }
    assert_eq!(names_in(&folder), ["inside"]);
}

/// 7z 会打开管道，没有人往里写就永远等着。
#[tokio::test]
async fn a_pipe_is_refused_instead_of_waited_for() {
    if !seven_zip_available() {
        return;
    }
    let dir = tempdir().unwrap();
    let folder = dir.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let pipe = folder.join("pipe");
    assert!(std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap()
        .success());

    let created = create_archive_with_progress(
        request(
            vec![folder],
            &dir.path().join("a.zip"),
            ArchiveFormat::Zip,
            None,
        ),
        CancellationToken::new(),
        |_| {},
    )
    .await;

    match created {
        Err(FileError::InvalidInput { path, .. }) => assert_eq!(path, pipe),
        other => panic!("unexpected outcome: {other:?}"),
    }
    assert_eq!(names_in(dir.path()), ["folder"]);
}
