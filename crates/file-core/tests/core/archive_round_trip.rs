//! 压进去再解出来是一样的东西。没装 7z 时只试 tar。
//!
//! `whatever_goes_into_an_archive_comes_out_the_same` 随便种一棵树：`ROUND_TRIP_SECONDS` 跑多久（不给跑一棵），
//! `ROUND_TRIP_SEED` 从哪个种子起，`ROUND_TRIP_ODD=1` 名字里还有换行和不是 UTF-8 的字节。

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::symlink;
use std::time::{Duration, Instant, UNIX_EPOCH};

use file_core::{
    extract_archive_members_with_controls_and_progress, list_archive_members,
    ArchiveMemberExtractionRequest,
};
use tokio_util::sync::CancellationToken;

use super::archive::{
    create, extract, gbk_zip_bytes, into_archive_folder, request, seven_zip_available, smart,
};
use super::planted::{self, any_name, assert_same, make_removable, plant, Dice, Planted};
use super::*;

fn formats() -> Vec<ArchiveFormat> {
    let mut formats = vec![ArchiveFormat::TarGz];
    if seven_zip_available() {
        formats.extend([ArchiveFormat::Zip, ArchiveFormat::SevenZip]);
    }
    formats
}

async fn take_out(sources: Vec<PathBuf>, destination: &Path, password: Option<&str>) {
    extract_archive_members_with_controls_and_progress(
        ArchiveMemberExtractionRequest::new(sources, destination.to_path_buf())
            .with_password(password.and_then(ArchivePassword::new)),
        FileOperationControls::running(CancellationToken::new()),
        |_| {},
    )
    .await
    .unwrap();
}

/// 压缩包里存得下的那些：时间到秒，不存标签，解出来的文件夹都留着写权限（不然往里面解不进去）。
fn grown(directory: &Path) -> BTreeMap<PathBuf, Planted> {
    let mut grown = planted::grown(directory);
    for one in grown.values_mut() {
        one.modified.1 = 0;
        one.labels.clear();
        if one.kind == 'd' {
            one.mode |= 0o200;
        }
    }
    grown
}

fn make_old(path: &Path) {
    let long_ago = UNIX_EPOCH + Duration::from_secs(1_000_000_001);
    fs::File::open(path)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
}

/// 往上走的（`node_modules/.bin` 里全是）、指到外面的、绝对路径的、断了的，都原样出来。
#[tokio::test]
async fn links_come_out_pointing_where_they_did() {
    for format in formats() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("source/folder");
        fs::create_dir_all(folder.join("bin")).unwrap();
        fs::write(folder.join("a.txt"), "a").unwrap();
        for (name, target) in [
            ("up", "../a.txt"),
            ("outside", "../../../elsewhere"),
            ("absolute", "/etc/hostname"),
            ("root", "/"),
            ("broken", "missing/中文"),
            ("itself", "."),
        ] {
            symlink(target, folder.join("bin").join(name)).unwrap();
        }
        make_old(&folder.join("bin"));
        let archive = dir.path().join(format!("all.{}", format.extension()));
        create(request(vec![folder.clone()], &archive, format, None)).await;

        let whole = extract(into_archive_folder(&archive)).await.placed;
        let picked = dir.path().join("picked");
        take_out(vec![archive.join("folder")], &picked, None).await;

        let planted = grown(folder.parent().unwrap());
        for out in [whole, picked] {
            assert_same(&planted, &grown(&out), &format!("{format:?}"));
        }
    }
}

/// 包里先有一个指到外面的链接，再有一个装在它「里面」的文件。
#[tokio::test]
async fn nothing_is_written_through_a_link_in_the_archive() {
    if !seven_zip_available() {
        return;
    }
    let dir = tempdir().unwrap();
    let [outside, first, second] = ["outside", "1", "2"].map(|name| dir.path().join(name));
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&first).unwrap();
    fs::create_dir_all(second.join("d")).unwrap();
    symlink(&outside, first.join("d")).unwrap();
    fs::write(second.join("d/planted.txt"), "x").unwrap();
    let archive = dir.path().join("trap.zip");
    for (from, name) in [(&first, "d"), (&second, "d/planted.txt")] {
        let packed = std::process::Command::new("7z")
            .args(["a", "-snl", "-bso0", "-bsp0"])
            .arg(&archive)
            .arg(name)
            .current_dir(from)
            .status()
            .unwrap();
        assert!(packed.success());
    }

    let extracted = extract_archive_with_progress(
        into_archive_folder(&archive),
        CancellationToken::new(),
        |_| {},
    )
    .await;

    // 两样放不到一起：有一样没解出来，要说。
    assert!(
        matches!(extracted, Err(FileError::Archive { .. })),
        "{extracted:?}"
    );
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

/// 在这边 `\` 就是名字里的一个字；只有 Windows 上打的 zip 才拿它当分隔。
#[tokio::test]
async fn a_backslash_in_a_name_does_not_become_a_folder() {
    for format in formats() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("source/folder");
        fs::create_dir_all(folder.join("d\\e")).unwrap();
        for name in ["a\\b.txt", "ends\\", "d\\e/f.txt"] {
            fs::write(folder.join(name), name).unwrap();
        }
        let archive = dir.path().join(format!("all.{}", format.extension()));
        create(request(vec![folder.clone()], &archive, format, None)).await;

        let mut listed = scan_directory(archive.join("folder"), ScanOptions::default())
            .await
            .unwrap()
            .entries
            .into_iter()
            .map(|entry| entry.name().to_owned())
            .collect::<Vec<_>>();
        listed.sort();
        let whole = extract(into_archive_folder(&archive)).await.placed;
        let picked = dir.path().join("picked");
        take_out(vec![archive.join("folder")], &picked, None).await;

        assert_eq!(listed, ["a\\b.txt", "d\\e", "ends\\"], "{format:?}");
        let planted = grown(folder.parent().unwrap());
        for out in [whole, picked] {
            assert_same(&planted, &grown(&out), &format!("{format:?}"));
        }
    }
}

/// `*` 在 7z 的 `-o` 里是「换成包名」的意思，包名里的 `*`、`?` 是通配符。
#[tokio::test]
async fn an_archive_in_a_folder_with_a_star_in_its_name_is_taken_out_there() {
    for format in formats() {
        let dir = tempdir().unwrap();
        let place = dir.path().join("*重要*");
        fs::create_dir(&place).unwrap();
        fs::write(place.join("a.txt"), "a").unwrap();
        for name in ["*", "为什么?"] {
            let archive = place.join(format!("{name}.{}", format.extension()));
            create(request(vec![place.join("a.txt")], &archive, format, None)).await;

            let whole = extract(into_archive_folder(&archive)).await.placed;
            let picked = place.join(format!("picked {name}"));
            take_out(vec![archive.join("a.txt")], &picked, None).await;

            assert_eq!(whole, place.join(name));
            for out in [whole, picked] {
                assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"a", "{format:?}");
                fs::remove_dir_all(out).unwrap();
            }
        }
    }
}

/// Windows 自带的压缩只存本地时间，不说是哪个时区。
#[tokio::test]
async fn the_time_shown_inside_a_windows_zip_is_the_time_it_comes_out_with() {
    if !seven_zip_available() {
        return;
    }
    let dir = tempdir().unwrap();
    let archive = dir.path().join("windows.zip");
    fs::write(
        &archive,
        gbk_zip_bytes(&[(b"a.txt".to_vec(), b"a".to_vec())]),
    )
    .unwrap();

    let listed = list_archive_members(&archive).await.unwrap()[0].modified;
    let out = extract(smart(&archive)).await.placed;

    assert_eq!(listed, Some(fs::metadata(out).unwrap().modified().unwrap()));
}

#[tokio::test]
async fn whatever_goes_into_an_archive_comes_out_the_same() {
    let asked = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|given| given.parse().expect("整数"))
    };
    let lasting = Duration::from_secs(asked("ROUND_TRIP_SECONDS").unwrap_or(0));
    let mut seed: u64 = asked("ROUND_TRIP_SEED").unwrap_or(1);
    let odd = asked("ROUND_TRIP_ODD") == Some(1);
    let started = Instant::now();
    loop {
        let mut dice = Dice::seeded(seed);
        let dir = tempdir().unwrap();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        plant(&mut dice, &source, 0, odd);
        for format in formats() {
            let password = match format {
                ArchiveFormat::TarGz => None,
                _ => dice.pick(&[None, Some("-p\"x *")]),
            };
            comes_out_the_same(&mut dice, &source, dir.path(), format, password, seed).await;
        }
        make_removable(dir.path());
        seed += 1;
        if started.elapsed() >= lasting {
            break;
        }
    }
}

async fn comes_out_the_same(
    dice: &mut Dice,
    source: &Path,
    dir: &Path,
    format: ArchiveFormat,
    password: Option<&str>,
    seed: u64,
) {
    let which = format!("种子 {seed} {format:?} 密码 {password:?}");
    println!("{which}");
    let planted = grown(source);
    let all_utf8 = planted.keys().all(|path| path.to_str().is_some());
    let on_one_line = planted
        .keys()
        .all(|path| !path.as_os_str().as_encoded_bytes().contains(&b'\n'));
    let sayable = match format {
        ArchiveFormat::TarGz => true,
        // 7z 列目录时把换行打成 `_`，按那个名字找不到它；zip 里写不了不是 UTF-8 的名字，建之前就说。
        ArchiveFormat::Zip => on_one_line && all_utf8,
        _ => on_one_line,
    };
    if !sayable {
        return;
    }
    let tops = fs::read_dir(source)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    let place = dir.join(format.extension()).join(any_name(dice, false));
    fs::create_dir_all(&place).unwrap();
    let mut name = any_name(dice, false);
    name.push(".");
    name.push(format.extension());
    let archive = place.join(name);
    create(request(tops.clone(), &archive, format, password)).await;

    // 加了密的 7z 连名字都看不到。
    if password.is_none() {
        let listed = list_archive_members(&archive)
            .await
            .unwrap()
            .into_iter()
            .map(|member| PathBuf::from(member.path.trim_end_matches('/')))
            .collect::<BTreeSet<_>>();
        if all_utf8 {
            assert_eq!(listed, planted.keys().cloned().collect(), "{which}");
        }
        // 名字认成了什么都行，同一个文件夹只能有一个名字。
        for path in &listed {
            let folder = path.parent().unwrap();
            assert!(
                folder == Path::new("") || listed.contains(folder),
                "{which} {path:?} 的文件夹没列出来"
            );
        }

        let picked = dice.pick(&tops.iter().collect::<Vec<_>>());
        let picked = Path::new(picked.file_name().unwrap());
        if all_utf8 {
            let out = dir.join(format!("picked {}", format.extension()));
            take_out(vec![archive.join(picked)], &out, password).await;
            let expected = planted
                .iter()
                .filter(|(path, _)| path.starts_with(picked))
                .map(|(path, one)| (path.clone(), one.clone()))
                .collect();
            assert_same(&expected, &grown(&out), &format!("{which} 只解 {picked:?}"));
        }
    }
    let extraction =
        into_archive_folder(&archive).with_password(password.and_then(ArchivePassword::new));
    let whole = extract(extraction).await.placed;
    if all_utf8 || format == ArchiveFormat::TarGz {
        assert_same(&planted, &grown(&whole), &which);
    } else {
        // 不是 UTF-8 的名字按认出的编码写出来，比名字以外的。
        let contents = |tree: BTreeMap<PathBuf, Planted>| {
            let mut contents = tree.into_values().collect::<Vec<_>>();
            contents.sort();
            contents
        };
        assert!(contents(planted) == contents(grown(&whole)), "{which}");
    }
}
