//! 真的传一遍：写进文件夹、重名、校验不对重传、声明的大小不对、取消。

use std::time::Duration;

use futures_util::StreamExt;

use crate::device::{FileMetadata, PrepareUploadResponse};
use crate::ReceiveEvent;

use super::events::wait_for;
use super::{
    files_map, meta, post, prepare, sha256_hex, spawn_receive, ReceiveServer, TEST_TIMEOUT,
};

/// 走完整 prepare → upload 流程，返回 (server, session, tokens)。
pub(super) async fn run_trusted_session(
    files: Vec<(&str, FileMetadata)>,
) -> (ReceiveServer, PrepareUploadResponse) {
    let server = spawn_receive(true, Duration::from_secs(10)).await;
    let response = prepare(&server, files_map(files)).await;
    assert_eq!(response.status(), 201);
    let payload: PrepareUploadResponse = response.json().await.unwrap();
    (server, payload)
}

pub(super) async fn upload_text(
    server: &ReceiveServer,
    session: &PrepareUploadResponse,
    file_id: &str,
    body: &str,
) -> reqwest::Response {
    post(
        server,
        &format!(
            "/api/localsend/v2/upload?sessionId={}&fileId={file_id}&token={}",
            session.session_id, session.files[file_id],
        ),
    )
    .body(body.to_string())
    .send()
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_writes_files_and_emits_finished() {
    let (mut server, session) = run_trusted_session(vec![
        ("0", meta("0", "a.txt", 5)),
        ("1", meta("1", "b.txt", 5)),
    ])
    .await;

    assert_eq!(
        upload_text(&server, &session, "0", "hello").await.status(),
        200
    );
    assert_eq!(
        upload_text(&server, &session, "1", "world").await.status(),
        200
    );

    let event = wait_for(&mut server.events, |e| {
        matches!(e, ReceiveEvent::ReceiveFinished { .. })
    })
    .await;
    let ReceiveEvent::ReceiveFinished { session_id, report } = event else {
        unreachable!()
    };
    let (saved_paths, failed) = (report.saved_paths(), report.failures());
    assert_eq!(session_id, session.session_id);
    assert_eq!(saved_paths.len(), 2);
    assert!(failed.is_empty());
    let names: Vec<String> = saved_paths
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert!(names.contains(&"a.txt".to_string()));
    assert!(names.contains(&"b.txt".to_string()));
    let a = std::fs::read(server._dir.path().join("a.txt")).unwrap();
    assert_eq!(a, b"hello");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_dedups_existing_names_with_suffix() {
    let (server, session) = run_trusted_session(vec![("0", meta("0", "a.txt", 3))]).await;
    std::fs::write(server._dir.path().join("a.txt"), b"old").unwrap();
    assert_eq!(
        upload_text(&server, &session, "0", "new").await.status(),
        200
    );
    // 重名规则：写进 "a (1).txt"，不覆盖既有文件（R8）。
    assert_eq!(
        std::fs::read(server._dir.path().join("a.txt")).unwrap(),
        b"old"
    );
    assert_eq!(
        std::fs::read(server._dir.path().join("a (1).txt")).unwrap(),
        b"new"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_checksum_mismatch_may_be_resent_until_the_third_attempt() {
    let mut checksum_meta = meta("0", "sum.txt", 5);
    checksum_meta.sha256 = Some(sha256_hex(b"hello"));
    let (mut server, session) = run_trusted_session(vec![("0", checksum_meta)]).await;

    // 前两次不对：422，文件退回待收，会话没结束。
    for _ in 0..2 {
        let response = upload_text(&server, &session, "0", "hellx").await;
        assert_eq!(response.status(), 422);
    }
    assert!(!matches!(
        server.events.try_recv(),
        Ok(ReceiveEvent::ReceiveFinished { .. })
    ));
    // 第三次还不对：判失败、删半成品。
    let response = upload_text(&server, &session, "0", "hellx").await;
    assert_eq!(response.status(), 422);
    let event = wait_for(&mut server.events, |e| {
        matches!(e, ReceiveEvent::ReceiveFinished { .. })
    })
    .await;
    let ReceiveEvent::ReceiveFinished { report, .. } = event else {
        unreachable!()
    };
    let (saved_paths, failed) = (report.saved_paths(), report.failures());
    assert!(saved_paths.is_empty());
    assert_eq!(
        failed,
        [crate::FileFailure {
            file_name: "sum.txt".to_owned(),
            reason: crate::TransferFailure::ChecksumMismatch,
        }]
    );
    assert!(!server._dir.path().join("sum.txt").exists());
}

/// 对方发的比声明的多：多出来的那一块一到就判大小不符，不等它发完，多的也不落盘。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upload_longer_than_declared_is_refused_as_soon_as_it_overflows() {
    use futures_util::StreamExt;
    let (mut server, session) = run_trusted_session(vec![("0", meta("0", "small.txt", 5))]).await;
    // 先发 12 个字节，之后既不发也不结束：只有边收边比大小才回得了话。
    let body =
        futures_util::stream::once(async { Ok::<_, std::io::Error>(b"hello, world".to_vec()) })
            .chain(futures_util::stream::pending());
    let upload = post(
        &server,
        &format!(
            "/api/localsend/v2/upload?sessionId={}&fileId=0&token={}",
            session.session_id, session.files["0"],
        ),
    )
    .body(reqwest::Body::wrap_stream(body))
    .send();

    let response = tokio::time::timeout(TEST_TIMEOUT, upload)
        .await
        .expect("an overflowing upload must be answered before it ends")
        .unwrap();
    assert_eq!(response.status(), 400);
    let event = wait_for(&mut server.events, |e| {
        matches!(e, ReceiveEvent::ReceiveFinished { .. })
    })
    .await;
    let ReceiveEvent::ReceiveFinished { report, .. } = event else {
        unreachable!()
    };
    assert_eq!(
        report.failures(),
        [crate::FileFailure {
            file_name: "small.txt".to_owned(),
            reason: crate::TransferFailure::SizeMismatch(5),
        }]
    );
    assert!(!server._dir.path().join("small.txt").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resent_file_lands_in_the_same_place_after_a_mismatch() {
    let mut checksum_meta = meta("0", "sum.txt", 5);
    checksum_meta.sha256 = Some(sha256_hex(b"hello"));
    let (server, session) = run_trusted_session(vec![("0", checksum_meta)]).await;

    assert_eq!(
        upload_text(&server, &session, "0", "hellx").await.status(),
        422
    );
    assert_eq!(
        upload_text(&server, &session, "0", "hello").await.status(),
        200
    );

    assert_eq!(
        std::fs::read(server._dir.path().join("sum.txt")).unwrap(),
        b"hello"
    );
    assert_eq!(std::fs::read_dir(server._dir.path()).unwrap().count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_arrives_with_its_structure_beside_an_existing_one() {
    let (mut server, session) = run_trusted_session(vec![
        ("0", meta("0", "照片/a.txt", 1)),
        ("1", meta("1", "照片/2024/b.txt", 1)),
    ])
    .await;
    std::fs::create_dir(server._dir.path().join("照片")).unwrap();

    assert_eq!(upload_text(&server, &session, "0", "a").await.status(), 200);
    assert_eq!(upload_text(&server, &session, "1", "b").await.status(), 200);

    let renamed = server._dir.path().join("照片 (1)");
    assert_eq!(std::fs::read(renamed.join("a.txt")).unwrap(), b"a");
    assert_eq!(
        std::fs::read(renamed.join("2024").join("b.txt")).unwrap(),
        b"b"
    );
    wait_for(&mut server.events, |e| {
        matches!(e, ReceiveEvent::ReceiveFinished { .. })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_name_climbing_out_of_the_receive_directory_is_refused() {
    let (server, session) = run_trusted_session(vec![("0", meta("0", "../evil.txt", 1))]).await;

    assert_eq!(upload_text(&server, &session, "0", "x").await.status(), 400);

    assert!(!server
        ._dir
        .path()
        .parent()
        .unwrap()
        .join("evil.txt")
        .exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_rejects_wrong_token_and_unknown_session() {
    let (server, session) = run_trusted_session(vec![("0", meta("0", "a.txt", 5))]).await;
    let bad_token = post(
        &server,
        &format!(
            "/api/localsend/v2/upload?sessionId={}&fileId=0&token=deadbeef",
            session.session_id,
        ),
    )
    .body("hello")
    .send()
    .await
    .unwrap();
    assert_eq!(bad_token.status(), 403);
    let unknown = post(
        &server,
        &format!(
            "/api/localsend/v2/upload?sessionId=nope&fileId=0&token={}",
            session.files["0"],
        ),
    )
    .body("hello")
    .send()
    .await
    .unwrap();
    assert_eq!(unknown.status(), 403);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_deletes_partials_and_keeps_done_files() {
    let (mut server, session) = run_trusted_session(vec![
        ("0", meta("0", "done.txt", 5)),
        ("1", meta("1", "partial.bin", 100)),
    ])
    .await;
    assert_eq!(
        upload_text(&server, &session, "0", "hello").await.status(),
        200
    );

    // 先发 3 字节、之后既不发完也不断开：半成品确定落盘、槽位保持 pending。直接断开
    // 不可靠——对端 RST 时服务端可能还没读走缓冲里的数据。
    let stalled_body = futures_util::stream::iter([Ok::<_, std::io::Error>(
        axum::body::Bytes::from_static(b"abc"),
    )])
    .chain(futures_util::stream::pending());
    let stalled_upload = tokio::spawn(
        post(
            &server,
            &format!(
                "/api/localsend/v2/upload?sessionId={}&fileId=1&token={}",
                session.session_id, session.files["1"],
            ),
        )
        .body(reqwest::Body::wrap_stream(stalled_body))
        .send(),
    );
    let partial = server._dir.path().join(".partial.bin.part");
    // 发送与服务端写盘是异步的：轮询等半成品出现。
    let mut appeared = false;
    for _ in 0..50 {
        if partial.exists() {
            appeared = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(appeared, "partial file never appeared");
    assert_eq!(std::fs::read(&partial).unwrap(), b"abc");

    // 上传还连着时取消（先断开的话，断开本身就让这个文件失败、会话收尾了）。
    assert_eq!(
        post(
            &server,
            &format!("/api/localsend/v2/cancel?sessionId={}", session.session_id)
        )
        .send()
        .await
        .unwrap()
        .status(),
        200
    );
    let event = wait_for(&mut server.events, |e| {
        matches!(e, ReceiveEvent::ReceiveFinished { .. })
    })
    .await;
    let ReceiveEvent::ReceiveFinished { report, .. } = event else {
        unreachable!()
    };
    assert_eq!(report.saved_paths().len(), 1);
    assert!(report.failures().is_empty());
    assert!(report
        .files
        .iter()
        .any(|file| file.file_name == "partial.bin"
            && file.outcome == crate::ReceivedOutcome::Canceled));
    // cancel 清理语义：正在收的那一次上传停下时删掉半成品（比结果晚一点点），已完成文件保留。
    while partial.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(!server._dir.path().join("partial.bin").exists());
    assert_eq!(
        std::fs::read(server._dir.path().join("done.txt")).unwrap(),
        b"hello"
    );
    stalled_upload.abort();
}

/// 一个文件夹里十万个文件：对方先发来的清单有二十多兆，照样收，进度也认得出是哪个文件。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_of_a_hundred_thousand_files_can_be_sent() {
    let mut server = spawn_receive(true, Duration::from_secs(10)).await;
    let files = (0..100_000)
        .map(|index| {
            let listed = FileMetadata {
                sha256: Some("0".repeat(64)),
                // 清单里的键才算数，里面写的编号是对方随手填的。
                ..meta("", &format!("照片/2024/夏天/IMG_{index:06}.jpg"), 3_000_000)
            };
            (index.to_string(), listed)
        })
        .collect();

    let response = prepare(&server, files).await;

    assert_eq!(response.status(), 201);
    let ReceiveEvent::RequestAccepted { files, .. } = wait_for(&mut server.events, |event| {
        matches!(event, ReceiveEvent::RequestAccepted { .. })
    })
    .await
    else {
        unreachable!()
    };
    let ids: std::collections::HashSet<_> = files.into_iter().map(|file| file.id).collect();
    assert_eq!(ids.len(), 100_000);
}
