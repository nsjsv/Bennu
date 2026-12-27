use std::ffi::OsString;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;

use super::*;
use crate::archive_listing::StoredMember;
use crate::{ArchivePassword, FileKind};

fn seven_zip_test_request(password: Option<ArchivePassword>) -> ArchiveExtractionRequest {
    ArchiveExtractionRequest {
        archive: PathBuf::from("/tmp/locked.7z"),
        landing_directory: PathBuf::from("/tmp"),
        placement: crate::ArchiveExtractionPlacement::ArchiveFolder,
        password,
    }
}

fn seven_zip_exit_status(code: i32) -> std::process::ExitStatus {
    std::process::ExitStatus::from_raw(code << 8)
}

/// 只有解进已有的文件夹时才不覆盖：新建的空文件夹里没有用户的文件。
#[tokio::test]
async fn only_extraction_beside_the_archive_refuses_to_overwrite() {
    let beside = ExtractionTarget::BesideArchive {
        landing: PathBuf::from("/tmp"),
        root: OsString::from("locked"),
    };
    let new_folder = ExtractionTarget::NewFolder(PathBuf::from("/tmp/locked"));
    for (target, renames) in [(beside, true), (new_folder, false)] {
        let request = seven_zip_test_request(None);
        let command = seven_zip_extract_command(Path::new("7z"), &request, &target, &[])
            .await
            .unwrap();
        let has_switch = command
            .as_std()
            .get_args()
            .any(|argument| argument == "-aou");
        assert_eq!(has_switch, renames, "{target:?}");
    }
}

#[test]
fn seven_zip_stdout_password_prompt_requires_password() {
    let request = seven_zip_test_request(None);
    let error = seven_zip_failure(
        &request.archive,
        request.password.is_some(),
        seven_zip_exit_status(255),
        b"Enter password:",
        b"Break signaled",
    );

    assert!(matches!(
        error,
        FileError::ArchivePasswordRequired { path } if path == request.archive
    ));
}

#[test]
fn seven_zip_wrong_password_reports_invalid_password() {
    let request = seven_zip_test_request(ArchivePassword::new("wrong"));
    let error = seven_zip_failure(
        &request.archive,
        request.password.is_some(),
        seven_zip_exit_status(2),
        b"",
        b"Cannot open encrypted archive. Wrong password?",
    );

    assert!(matches!(
        error,
        FileError::ArchiveInvalidPassword { path } if path == request.archive
    ));
}

/// 坏掉的包不是要密码：列出来的每个文件都带着 `Encrypted = -`，坏了的文件自己也可以叫 password。
#[test]
fn a_damaged_archive_does_not_ask_for_a_password() {
    let reason = |stdout: &str, stderr: &str| {
        let status = seven_zip_exit_status(2);
        let (stdout, stderr) = (stdout.as_bytes(), stderr.as_bytes());
        match seven_zip_failure(Path::new("/tmp/a.zip"), false, status, stdout, stderr) {
            FileError::Archive { message, .. } => message,
            other => panic!("{other:?}"),
        }
    };
    let listing = "Path = a.zip\nERRORS:\nUnexpected end of archive\nPhysical Size = 105\n\n\
                   ----------\nPath = x.txt\nEncrypted = -\n";
    assert_eq!(reason(listing, ""), "Unexpected end of archive");
    let damaged = "ERROR: CRC Failed : my password.txt";
    assert_eq!(reason("", damaged), damaged);
}

fn listed(path: &str, len: u64, encrypted: bool, block: Option<u64>) -> SevenZipListedEntry {
    SevenZipListedEntry {
        member: StoredMember {
            stored_path: path.as_bytes().to_vec(),
            kind: FileKind::File,
            len,
            modified: None,
            backslash_separates: false,
        },
        encrypted,
        block,
    }
}

/// solid block 只能从块头按顺序解：块尾的小文件要先解完前面的大文件，
/// 代价反而最大。试解要挑“块内到它为止”累计最少的那个。
#[test]
fn password_probe_picks_the_cheapest_encrypted_file_to_decode() {
    let entries = vec![
        SevenZipListedEntry {
            member: StoredMember {
                stored_path: b"dir".to_vec(),
                kind: FileKind::Directory,
                len: 0,
                modified: None,
                backslash_separates: false,
            },
            encrypted: false,
            block: None,
        },
        listed("empty.txt", 0, false, None),
        listed("big.bin", 3_000_000_000, true, Some(0)),
        listed("tiny-after-big.txt", 10, true, Some(0)),
        listed("medium-first-in-block.bin", 5_000, true, Some(1)),
        listed("small-second-in-block.txt", 100, true, Some(1)),
    ];

    assert_eq!(
        password_probe_entry(&entries).map(|entry| entry.member.stored_path.as_slice()),
        Some(&b"medium-first-in-block.bin"[..])
    );
    assert!(password_probe_entry(&entries[..2]).is_none());
}
