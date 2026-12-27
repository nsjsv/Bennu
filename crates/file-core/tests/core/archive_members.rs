//! 把包里的一部分解出来：拖出、复制包内成员，打开包内的一个文件。没装 7z 时只试 tar。

use std::os::unix::fs::{symlink, PermissionsExt};
use std::process::Command;

use file_core::{
    extract_archive_members_with_controls_and_progress, materialize_archive_member_for_open,
    ArchiveMemberExtractionRequest,
};
use tokio_util::sync::CancellationToken;

use super::archive::{assert_monotonic, gbk_zip_bytes, seven_zip_available};
use super::*;

/// `source` 里的每一项打进 `archive`，按后缀选工具。
fn pack(archive: &Path, source: &Path) {
    let mut command = if archive
        .extension()
        .is_some_and(|extension| extension == "tar")
    {
        let mut command = Command::new("tar");
        command.arg("-cf").arg(archive);
        command
    } else {
        let mut command = Command::new("7z");
        command.args(["a", "-snl", "-bso0", "-bsp0"]).arg(archive);
        command
    };
    assert!(command
        .arg(".")
        .current_dir(source)
        .status()
        .unwrap()
        .success());
}

async fn take_out(
    sources: Vec<PathBuf>,
    destination: &Path,
) -> Result<Vec<ArchiveProgress>, FileError> {
    let mut updates = Vec::new();
    extract_archive_members_with_controls_and_progress(
        ArchiveMemberExtractionRequest::new(sources, destination.to_path_buf()),
        FileOperationControls::running(CancellationToken::new()),
        |progress| updates.push(progress),
    )
    .await
    .map(|_| updates)
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn archives_to_try(directory: &Path) -> Vec<PathBuf> {
    let mut names = vec!["a.tar"];
    if seven_zip_available() {
        names.extend(["a.zip", "a.7z"]);
    }
    names.into_iter().map(|name| directory.join(name)).collect()
}

#[tokio::test]
async fn folders_taken_out_of_an_archive_keep_everything_inside() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir_all(source.join("docs/deep")).unwrap();
    fs::create_dir_all(source.join("docs/empty")).unwrap();
    fs::create_dir_all(source.join("docs/locked/inner")).unwrap();
    fs::write(source.join("docs/a.txt"), "a").unwrap();
    fs::write(source.join("docs/*"), "star").unwrap();
    fs::write(source.join("docs/deep/b.txt"), "b").unwrap();
    fs::write(source.join("a.txt"), "top").unwrap();
    fs::write(source.join("other.txt"), "other").unwrap();
    symlink("deep/b.txt", source.join("docs/link")).unwrap();
    let read_only = fs::Permissions::from_mode(0o555);
    fs::set_permissions(source.join("docs/locked"), read_only).unwrap();

    for archive in archives_to_try(dir.path()) {
        pack(&archive, &source);
        let out = tempdir().unwrap();
        let updates = take_out(
            vec![
                archive.join("docs"),
                archive.join("docs/deep"),
                archive.join("a.txt"),
            ],
            out.path(),
        )
        .await
        .unwrap();

        // 装在选中文件夹里的 `deep` 跟着它走，不另放一份；没选的不出来，也没留下临时文件夹。
        assert_eq!(names_in(out.path()), ["a.txt", "docs"], "{archive:?}");
        let docs = out.path().join("docs");
        assert_eq!(
            names_in(&docs),
            ["*", "a.txt", "deep", "empty", "link", "locked"]
        );
        assert_eq!(fs::read_to_string(docs.join("a.txt")).unwrap(), "a");
        assert_eq!(fs::read_to_string(docs.join("*")).unwrap(), "star");
        assert_eq!(fs::read_to_string(docs.join("deep/b.txt")).unwrap(), "b");
        assert_eq!(
            fs::read_link(docs.join("link")).unwrap(),
            Path::new("deep/b.txt")
        );
        assert_eq!(fs::read_to_string(out.path().join("a.txt")).unwrap(), "top");
        assert_monotonic(&updates);
        let last = updates.last().unwrap();
        assert_eq!(last.completed_bytes, last.total_bytes);

        // 只读的文件夹单独拿也挪得动，拿出来还是只读的。
        take_out(vec![archive.join("docs/locked")], out.path())
            .await
            .unwrap();
        let locked = fs::metadata(out.path().join("locked")).unwrap();
        // 7z 给解出来的文件夹补上写权限。
        if archive.extension().unwrap() == "tar" {
            assert_eq!(locked.permissions().mode() & 0o777, 0o555);
        }
    }
}

#[tokio::test]
async fn members_never_land_on_or_go_through_what_is_already_there() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir_all(source.join("docs")).unwrap();
    fs::write(source.join("docs/a.txt"), "packed").unwrap();
    fs::write(source.join("notes.txt"), "packed").unwrap();

    for archive in archives_to_try(dir.path()) {
        pack(&archive, &source);
        let out = tempdir().unwrap();
        let elsewhere = tempdir().unwrap();
        // 悬空链接和指向别处的文件夹链接：跟着写就写到别处去了。
        symlink(
            elsewhere.path().join("planted"),
            out.path().join("notes.txt"),
        )
        .unwrap();
        symlink(elsewhere.path(), out.path().join("docs")).unwrap();

        take_out(
            vec![archive.join("docs"), archive.join("notes.txt")],
            out.path(),
        )
        .await
        .unwrap();

        assert!(names_in(elsewhere.path()).is_empty(), "{archive:?}");
        assert_eq!(
            names_in(out.path()),
            ["docs", "docs 2", "notes 2.txt", "notes.txt"]
        );
        assert_eq!(
            fs::read_to_string(out.path().join("docs 2/a.txt")).unwrap(),
            "packed"
        );
    }
}

#[tokio::test]
async fn nothing_appears_when_taking_members_out_fails() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir_all(source.join("docs")).unwrap();
    // 压不小的内容：包从中间截断时，前面的文件已经解出来了。
    let noise = (0..200_000_u32)
        .flat_map(|index| index.wrapping_mul(2_654_435_761).to_le_bytes())
        .collect::<Vec<_>>();
    fs::write(source.join("docs/a.bin"), &noise).unwrap();
    fs::write(source.join("docs/b.bin"), &noise).unwrap();
    let archive = dir.path().join("a.tar");
    pack(&archive, &source);
    let length = fs::metadata(&archive).unwrap().len();
    let file = fs::OpenOptions::new().write(true).open(&archive).unwrap();
    file.set_len(length * 3 / 4).unwrap();
    let out = tempdir().unwrap();

    assert!(take_out(vec![archive.join("docs")], out.path())
        .await
        .is_err());
    assert!(names_in(out.path()).is_empty());
}

/// 老的 Windows 程序拿 `\` 当分隔：包内看到的是文件夹，解出来也得是。
#[tokio::test]
async fn windows_separators_come_out_as_folders() {
    if !seven_zip_available() {
        return;
    }
    let dir = tempdir().unwrap();
    let archive = dir.path().join("windows.zip");
    let files = [("docs\\a.txt", "a"), ("docs\\deep\\b.txt", "b")]
        .map(|(name, contents)| (name.as_bytes().to_vec(), contents.as_bytes().to_vec()));
    fs::write(&archive, gbk_zip_bytes(&files)).unwrap();
    let out = tempdir().unwrap();

    take_out(vec![archive.join("docs")], out.path())
        .await
        .unwrap();
    let whole = super::archive::extract(super::archive::smart(&archive))
        .await
        .placed;

    assert_eq!(whole, dir.path().join("docs"));
    for docs in [whole, out.path().join("docs")] {
        assert_eq!(names_in(&docs), ["a.txt", "deep"]);
        assert_eq!(fs::read_to_string(docs.join("deep/b.txt")).unwrap(), "b");
    }
}

#[tokio::test]
async fn an_opened_member_is_private_read_only_and_follows_its_archive() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir(&source).unwrap();
    let archive = dir.path().join("a.tar");
    let open = || async {
        materialize_archive_member_for_open(
            &archive.join("secret.txt"),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap()
    };
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;

    fs::write(source.join("secret.txt"), "one").unwrap();
    pack(&archive, &source);
    let first = open().await;
    assert_eq!(first.file_name().unwrap(), "secret.txt");
    assert_eq!(fs::read_to_string(&first).unwrap(), "one");
    assert_eq!(mode(&first), 0o400);
    assert_eq!(mode(first.parent().unwrap()), 0o700);
    assert_eq!(mode(first.parent().unwrap().parent().unwrap()), 0o700);
    assert_eq!(
        open().await,
        first,
        "an unchanged archive is not read again"
    );

    // 换成一样大、修改时间也一样的另一份内容。
    let modified = fs::metadata(&archive).unwrap().modified().unwrap();
    fs::write(source.join("secret.txt"), "two").unwrap();
    pack(&archive, &source);
    fs::File::options()
        .write(true)
        .open(&archive)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(fs::read_to_string(open().await).unwrap(), "two");
}

/// 往包里追加同名的文件，旧的那份还在包里：打开、整包解压看到的都是后来的那一份。
#[tokio::test]
async fn a_file_stored_twice_is_the_later_one_everywhere() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir_all(source.join("notes")).unwrap();
    let note = source.join("notes/a.txt");
    fs::write(&note, "the first draft").unwrap();
    let tar = dir.path().join("a.tar");
    let run_tar = |mode: &str| {
        let mut command = Command::new("tar");
        command
            .arg(mode)
            .arg(&tar)
            .arg("notes")
            .current_dir(&source);
        assert!(command.status().unwrap().success());
    };
    run_tar("-cf");
    fs::write(&note, "final").unwrap();
    run_tar("-rf");
    let mut archives = vec![tar];
    if seven_zip_available() {
        let zip = dir.path().join("b.zip");
        let copies = ["the first draft", "final"]
            .map(|contents| (b"notes/a.txt".to_vec(), contents.as_bytes().to_vec()));
        fs::write(&zip, gbk_zip_bytes(&copies)).unwrap();
        archives.push(zip);
    }

    for archive in archives {
        let opened = materialize_archive_member_for_open(
            &archive.join("notes/a.txt"),
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(fs::read_to_string(opened).unwrap(), "final");

        let placed = super::archive::extract(super::archive::smart(&archive))
            .await
            .placed;
        assert_eq!(names_in(&placed), ["notes"]);
        assert_eq!(names_in(&placed.join("notes")), ["a.txt"]);
        let note = fs::read_to_string(placed.join("notes/a.txt")).unwrap();
        assert_eq!(note, "final");
    }
}
