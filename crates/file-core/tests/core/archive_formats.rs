//! 7z 还能处理的格式：单个文件压成的包、7z 风格的分卷。没装 7z 或造测试包的工具时跳过。

use std::process::Command;

use file_core::list_archive_members;

use super::archive::{extract, seven_zip_available, smart};
use super::*;

/// 跑一个造测试包的命令；本机没有这个工具时返回 false。
fn run(program: &str, arguments: &[&str], directory: &Path) -> bool {
    Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .status()
        .is_ok_and(|status| status.success())
}

/// 单个文件压成的包：进去看到的就是那个文件（xz、zstd、bzip2 不记名字，按包名去掉后缀），
/// 智能解压直接放出那个文件。
#[tokio::test]
async fn a_single_compressed_file_lists_and_extracts_as_that_file() {
    if !seven_zip_available() {
        return;
    }
    for (program, arguments, packed) in [
        ("gzip", &["note.txt"][..], "note.txt.gz"),
        ("xz", &["note.txt"][..], "note.txt.xz"),
        ("bzip2", &["note.txt"][..], "note.txt.bz2"),
        ("zstd", &["-q", "--rm", "note.txt"][..], "note.txt.zst"),
    ] {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("note.txt"), b"hello").unwrap();
        if !run(program, arguments, dir.path()) {
            continue;
        }
        let archive = dir.path().join(packed);

        let members = list_archive_members(&archive).await.unwrap();
        assert_eq!(
            members
                .iter()
                .map(|member| member.path.as_str())
                .collect::<Vec<_>>(),
            vec!["note.txt"],
            "{packed}"
        );

        let extraction = extract(smart(&archive)).await;
        assert_eq!(extraction.placed, dir.path().join("note.txt"), "{packed}");
        assert_eq!(fs::read(&extraction.placed).unwrap(), b"hello", "{packed}");
    }
}

/// 7z 风格的分卷从第一卷 `.7z.001` 打开：列得出、解得出，后面几卷 7z 自己接上。
#[tokio::test]
async fn split_volumes_open_from_the_first_one() {
    if !seven_zip_available() {
        return;
    }
    let dir = tempdir().unwrap();
    let payload: Vec<u8> = (0..20_000_u32)
        .flat_map(|value| value.to_le_bytes())
        .collect();
    fs::write(dir.path().join("data.bin"), &payload).unwrap();
    assert!(run(
        "7z",
        &["a", "-mx=0", "-v20k", "-bso0", "-bsp0", "parts.7z", "data.bin"],
        dir.path()
    ));
    fs::remove_file(dir.path().join("data.bin")).unwrap();
    let first = dir.path().join("parts.7z.001");
    assert!(dir.path().join("parts.7z.004").exists());

    let members = list_archive_members(&first).await.unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].path, "data.bin");

    let extraction = extract(smart(&first)).await;
    assert_eq!(extraction.placed, dir.path().join("data.bin"));
    assert_eq!(fs::read(&extraction.placed).unwrap(), payload);
}

/// 只有一个文件的 zip 也直接放出那个文件，不再套一层包名文件夹。
#[tokio::test]
async fn a_zip_holding_one_file_extracts_beside_it() {
    if !seven_zip_available() {
        return;
    }
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("report.pdf"), b"%PDF").unwrap();
    assert!(run(
        "7z",
        &["a", "-tzip", "-bso0", "-bsp0", "report.zip", "report.pdf"],
        dir.path()
    ));
    fs::remove_file(dir.path().join("report.pdf")).unwrap();

    let extraction = extract(smart(&dir.path().join("report.zip"))).await;
    assert_eq!(extraction.placed, dir.path().join("report.pdf"));

    // 名字已经被占了：照旧解进包名文件夹，原有的不动。
    let again = extract(smart(&dir.path().join("report.zip"))).await;
    assert_eq!(again.placed, dir.path().join("report"));
    assert!(again.placed.join("report.pdf").exists());
}

/// 新建时分卷：写出 `x.7z.001`、`.002`……，返回第一卷，从第一卷解得回来；同名的分卷已经在了
/// 就不建（不往别人的分卷里写）；tar 不能分卷。
#[tokio::test]
async fn split_creation_writes_numbered_volumes_that_open_again() {
    if !seven_zip_available() {
        return;
    }
    for format in [ArchiveFormat::SevenZip, ArchiveFormat::Zip] {
        let dir = tempdir().unwrap();
        let payload: Vec<u8> = (0..20_000_u32)
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let source = dir.path().join("data.bin");
        fs::write(&source, &payload).unwrap();
        let target = dir.path().join(format!("parts.{}", format.extension()));
        let mut creation = super::archive::request(vec![source.clone()], &target, format, None);
        creation.compression_level = ArchiveCompressionLevel::Store;
        creation.volume_size = std::num::NonZeroU64::new(20_000);

        let first = create_archive_with_progress(
            creation.clone(),
            tokio_util::sync::CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        let mut first_name = target.as_os_str().to_os_string();
        first_name.push(".001");
        assert_eq!(first, PathBuf::from(first_name), "{format:?}");
        assert!(!target.exists());
        let mut fourth_name = target.as_os_str().to_os_string();
        fourth_name.push(".004");
        assert!(Path::new(&fourth_name).exists(), "{format:?}");

        let again = create_archive_with_progress(
            creation,
            tokio_util::sync::CancellationToken::new(),
            |_| {},
        )
        .await;
        assert!(
            matches!(again, Err(FileError::CreateFile { .. })),
            "{again:?}"
        );

        fs::remove_file(&source).unwrap();
        let extraction = extract(smart(&first)).await;
        assert_eq!(extraction.placed, source, "{format:?}");
        assert_eq!(fs::read(&source).unwrap(), payload);
    }

    let dir = tempdir().unwrap();
    let source = dir.path().join("note.txt");
    fs::write(&source, b"x").unwrap();
    let mut tar = super::archive::request(
        vec![source],
        &dir.path().join("note.tar.gz"),
        ArchiveFormat::TarGz,
        None,
    );
    tar.volume_size = std::num::NonZeroU64::new(20_000);
    assert!(matches!(
        create_archive_with_progress(tar, tokio_util::sync::CancellationToken::new(), |_| {}).await,
        Err(FileError::InvalidInput { .. })
    ));
}

/// 检查压缩包：好包通过；中间坏了一个字节就报错（zip、7z 靠 CRC，tar.gz 靠 gzip 的校验）；
/// 带密码的包对的密码才通过，错的按密码错误报。
#[tokio::test]
async fn checking_tells_good_archives_from_damaged_ones() {
    use file_core::{check_archive_with_controls_and_progress, ArchiveCheckRequest};

    async fn check(archive: &Path, password: Option<&str>) -> Result<(), FileError> {
        check_archive_with_controls_and_progress(
            ArchiveCheckRequest {
                archive: archive.to_path_buf(),
                password: password.and_then(ArchivePassword::new),
            },
            FileOperationControls::running(tokio_util::sync::CancellationToken::new()),
            |_| {},
        )
        .await
    }

    let dir = tempdir().unwrap();
    // 不好压缩的内容：压出来的数据里改一个字节，解码一定对不上。
    let mut state = 0x2545_f491_u32;
    let payload: Vec<u8> = (0..200_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    let source = dir.path().join("data.bin");
    fs::write(&source, &payload).unwrap();
    let mut formats = vec![ArchiveFormat::TarGz];
    if seven_zip_available() {
        formats.extend([ArchiveFormat::Zip, ArchiveFormat::SevenZip]);
    }
    for format in formats {
        let archive = dir.path().join(format!("good.{}", format.extension()));
        super::archive::create(super::archive::request(
            vec![source.clone()],
            &archive,
            format,
            None,
        ))
        .await;
        check(&archive, None).await.unwrap();

        let damaged = dir.path().join(format!("damaged.{}", format.extension()));
        let mut bytes = fs::read(&archive).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xff;
        fs::write(&damaged, bytes).unwrap();
        assert!(check(&damaged, None).await.is_err(), "{format:?}");
    }

    if !seven_zip_available() {
        return;
    }
    let locked = dir.path().join("locked.zip");
    super::archive::create(super::archive::request(
        vec![source],
        &locked,
        ArchiveFormat::Zip,
        Some("secret"),
    ))
    .await;
    check(&locked, Some("secret")).await.unwrap();
    assert!(matches!(
        check(&locked, Some("wrong")).await,
        Err(FileError::ArchiveInvalidPassword { .. })
    ));
}
