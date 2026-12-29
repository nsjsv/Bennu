//! 新建压缩包时碰得到什么、碰不到什么。没装 7z 时只试 tar。

use std::os::unix::fs::symlink;

use file_core::{
    extract_archive_members_with_controls_and_progress, list_archive_members,
    ArchiveMemberExtractionRequest,
};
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
            matches!(
                created,
                Err(FileError::Refused {
                    reason: Refusal::ArchiveInsideItsSource,
                    ..
                })
            ),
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
        Err(FileError::Refused { path, .. }) => assert_eq!(path, pipe),
        other => panic!("unexpected outcome: {other:?}"),
    }
    assert_eq!(names_in(dir.path()), ["folder"]);
}

/// 选中几万个直接压缩：名字加起来比一条命令能带的（2 MB）还长。
#[tokio::test]
async fn a_selection_longer_than_a_command_line_is_packed_whole() {
    let dir = tempdir().unwrap();
    let sources: Vec<_> = (0..10_000)
        .map(|index| dir.path().join(format!("{index:0>240}")))
        .collect();
    for source in &sources {
        fs::write(source, "").unwrap();
    }
    for format in formats() {
        let archive = dir.path().join(format!("all.{}", format.extension()));

        create(request(sources.clone(), &archive, format, None)).await;

        let packed = member_names(&archive).await;
        assert_eq!(packed.len(), sources.len(), "{format:?}");
        assert!(sources
            .iter()
            .zip(&packed)
            .all(|(path, name)| path.ends_with(name)));
    }
}

/// 名字按字面用：空格、引号、开头的 `-` 和 `@` 都不是别的意思。
#[tokio::test]
async fn odd_names_are_packed_and_taken_out_as_they_are() {
    let odd = [" spaces ", "\"quoted\"", "-rf", "@list"];
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir(&source).unwrap();
    for name in odd {
        fs::write(source.join(name), name).unwrap();
    }
    for format in formats() {
        let archive = dir.path().join(format!("odd.{}", format.extension()));
        let sources = odd.iter().map(|name| source.join(name)).collect();
        create(request(sources, &archive, format, None)).await;

        let out = dir.path().join(format!("out.{}", format.extension()));
        let members = names_in(&source)
            .iter()
            .map(|name| archive.join(name))
            .collect();
        extract_archive_members_with_controls_and_progress(
            ArchiveMemberExtractionRequest::new(members, out.clone()),
            FileOperationControls::running(CancellationToken::new()),
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(names_in(&out), names_in(&source), "{format:?}");
        for name in odd {
            assert_eq!(fs::read_to_string(out.join(name)).unwrap(), name);
        }
    }
}
