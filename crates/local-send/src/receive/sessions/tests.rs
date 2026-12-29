//! 会话层的单元测试：写盘失败与中途断开。

use super::*;
use crate::failure::FileFailure;

const SESSION: &str = "session";
const FILE: &str = "file";
const OWNER: &str = "SENDER";

fn file_metadata(file_name: &str, size: u64) -> FileMetadata {
    FileMetadata {
        id: FILE.into(),
        file_name: file_name.into(),
        size,
        file_type: None,
        sha256: None,
        preview: None,
    }
}

fn arrival(download_dir: &Path) -> Arrival<'_> {
    Arrival {
        owner: OWNER,
        port: 53317,
        download_dir,
    }
}

/// 开好一次只有一个文件的会话，返回它的上传参数。
async fn one_file_session(
    download_dir: PathBuf,
    file_name: &str,
    size: u64,
) -> (
    Arc<ReceiveSessions>,
    UploadQuery,
    mpsc::Receiver<ReceiveEvent>,
) {
    let (events, events_rx) = mpsc::channel(16);
    let sessions = ReceiveSessions::new(SessionEvents::Inbox(events));
    let files = HashMap::from([(FILE.to_owned(), file_metadata(file_name, size))]);
    let response = sessions.open(SESSION, arrival(&download_dir), &files).await;
    let query = UploadQuery {
        session_id: SESSION.into(),
        file_id: FILE.into(),
        token: response.files[FILE].clone(),
    };
    (sessions, query, events_rx)
}

#[tokio::test]
async fn a_full_queue_keeps_the_end_of_the_session_even_if_the_request_goes_away() {
    let directory = tempfile::tempdir().unwrap();
    let (sessions, _, mut events) =
        one_file_session(directory.path().to_path_buf(), "note.txt", 50).await;
    let capacity = events.max_capacity() as u64;
    for received in 1..=capacity + 1 {
        sessions.events.progress(SESSION, FILE, received);
    }
    {
        let mut ending = std::pin::pin!(sessions.end_session(SESSION));
        assert!(futures_util::poll!(&mut ending).is_pending());
    }
    for expected in 1..=capacity {
        assert!(matches!(
            events.try_recv().unwrap(),
            ReceiveEvent::ReceiveProgress { received, .. } if received == expected
        ));
    }
    assert!(matches!(
        tokio::time::timeout(crate::integration::TEST_TIMEOUT, events.recv()).await.unwrap(),
        Some(ReceiveEvent::ReceiveFinished { session_id, .. }) if session_id == SESSION
    ));
}

/// /dev/full 能打开，写入时报 ENOSPC：等同于写到一半磁盘满了。
#[tokio::test]
async fn a_file_that_cannot_reach_the_disk_fails_instead_of_reporting_success() {
    let Ok(mut full) = tokio::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .await
    else {
        return;
    };
    let meta = file_metadata("note.txt", 5);

    let written = write_body(
        &mut full,
        Body::from("hello"),
        &meta,
        &CancellationToken::new(),
        |_| {},
    )
    .await;

    assert!(matches!(written, Err(ReceiveFailure::Write(_))));
}

/// 上传中途断了：这个文件算失败、半截删掉；对方再发同一个文件不收（发送端断了不续传）。
#[tokio::test]
async fn an_interrupted_upload_fails_the_file_and_a_resend_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let (sessions, query, mut events) =
        one_file_session(directory.path().to_path_buf(), "note.txt", 5).await;
    let broken_body = Body::from_stream(futures_util::stream::iter(vec![
        Ok(axum::body::Bytes::from_static(b"he")),
        Err(std::io::Error::other("connection dropped")),
    ]));

    let (broken, _) = sessions.upload(OWNER, &query, broken_body).await;
    let (resent, _) = sessions.upload(OWNER, &query, Body::from("hello")).await;

    assert_eq!(broken, StatusCode::BAD_REQUEST);
    assert_ne!(resent, StatusCode::OK);
    let ReceiveEvent::ReceiveFinished { report, .. } = events.recv().await.unwrap() else {
        panic!("the session should finish with the failed file");
    };
    assert!(matches!(
        &report.failures()[..],
        [FileFailure { file_name, reason: TransferFailure::ConnectionLost(reason) }]
            if file_name == "note.txt" && reason.contains("connection dropped")
    ));
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn only_the_sender_that_opened_a_session_can_upload_or_cancel_it() {
    let directory = tempfile::tempdir().unwrap();
    let (sessions, query, _events) =
        one_file_session(directory.path().to_path_buf(), "note.txt", 5).await;

    let (status, _) = sessions
        .upload("SOMEONE ELSE", &query, Body::from("hello"))
        .await;

    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        sessions.cancel_from("SOMEONE ELSE", SESSION).await,
        StatusCode::FORBIDDEN
    );
    assert!(!sessions.is_empty().await);
    assert_eq!(sessions.cancel_from(OWNER, SESSION).await, StatusCode::OK);
    assert!(sessions.is_empty().await);
}

fn names_in(directory: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// 一边收一边看：收完之前只有隐藏的半成品，同一个文件不同时收第二份；会话取消后半成品没了。
#[tokio::test]
async fn an_unfinished_file_never_has_the_final_name_and_goes_with_its_session() {
    let directory = tempfile::tempdir().unwrap();
    let (sessions, query, _events) =
        one_file_session(directory.path().to_path_buf(), "note.txt", 5).await;
    let (chunks, body) = mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(1);
    let body = futures_util::stream::unfold(body, |mut body| async move {
        body.recv().await.map(|chunk| (chunk, body))
    });
    let uploading = sessions.upload(OWNER, &query, Body::from_stream(body));
    let ending = async {
        chunks
            .send(Ok(axum::body::Bytes::from_static(b"he")))
            .await
            .unwrap();
        while names_in(directory.path()).is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(names_in(directory.path()), [".note.txt.part"]);
        let (second, _) = sessions.upload(OWNER, &query, Body::from("hello")).await;
        assert_eq!(second, StatusCode::CONFLICT);
        sessions.end_session(SESSION).await;
    };

    let ((status, _), ()) = tokio::join!(uploading, ending);

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(names_in(directory.path()).is_empty());
}

/// 上一次没收成的会话还开着，这期间重新收到、用户自己建的同名文件都不归它：取消它不碰它们。
#[tokio::test]
async fn canceling_an_old_session_leaves_files_that_came_later() {
    let directory = tempfile::tempdir().unwrap();
    let (events, _events) = mpsc::channel(64);
    let sessions = ReceiveSessions::new(SessionEvents::Inbox(events));
    let files = HashMap::from([
        (FILE.to_owned(), file_metadata("IMG.jpg", 5)),
        ("other".to_owned(), file_metadata("other.jpg", 5)),
    ]);
    let query = |session: &str, response: &PrepareUploadResponse| UploadQuery {
        session_id: session.into(),
        file_id: FILE.into(),
        token: response.files[FILE].clone(),
    };
    let first = sessions
        .open("first", arrival(directory.path()), &files)
        .await;
    let broken = Body::from_stream(futures_util::stream::iter(vec![
        Ok(axum::body::Bytes::from_static(b"he")),
        Err(std::io::Error::other("connection dropped")),
    ]));
    sessions
        .upload(OWNER, &query("first", &first), broken)
        .await;
    let second = sessions
        .open("second", arrival(directory.path()), &files)
        .await;
    let (received, _) = sessions
        .upload(OWNER, &query("second", &second), Body::from("hello"))
        .await;
    assert_eq!(received, StatusCode::OK);

    assert!(sessions.end_session("first").await);

    assert_eq!(names_in(directory.path()), ["IMG.jpg"]);
    assert_eq!(
        std::fs::read(directory.path().join("IMG.jpg")).unwrap(),
        b"hello"
    );
}

/// 两个文件（`first.txt`、`second.txt`，各 5 字节）的会话。
async fn two_file_session(
    download_dir: &Path,
) -> (
    Arc<ReceiveSessions>,
    [UploadQuery; 2],
    mpsc::Receiver<ReceiveEvent>,
) {
    let (events, events_rx) = mpsc::channel(16);
    let sessions = ReceiveSessions::new(SessionEvents::Inbox(events));
    let files = ["first.txt", "second.txt"].map(|name| (name.to_owned(), file_metadata(name, 5)));
    let response = sessions
        .open(SESSION, arrival(download_dir), &HashMap::from(files))
        .await;
    let queries = ["first.txt", "second.txt"].map(|name| UploadQuery {
        session_id: SESSION.into(),
        file_id: name.into(),
        token: response.files[name].clone(),
    });
    (sessions, queries, events_rx)
}

/// 会话的结果；一直等不到（拨快的时钟走了一天）就是会话挂着没人收尾。
async fn report_of(events: &mut mpsc::Receiver<ReceiveEvent>) -> ReceiveReport {
    let ended = async {
        loop {
            if let Some(ReceiveEvent::ReceiveFinished { report, .. }) = events.recv().await {
                return report;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(24 * 60 * 60), ended)
        .await
        .expect("the session is still open a day later")
}

/// 收了一个，对方的程序就关了：剩下的不会来了。
#[tokio::test(start_paused = true)]
async fn a_sender_that_leaves_between_files_ends_the_session() {
    let directory = tempfile::tempdir().unwrap();
    let (sessions, [first, _], mut events) = two_file_session(directory.path()).await;
    let (status, _) = sessions.upload(OWNER, &first, Body::from("hello")).await;
    assert_eq!(status, StatusCode::OK);

    let report = report_of(&mut events).await;

    assert_eq!(report.saved_paths(), [directory.path().join("first.txt")]);
    assert_eq!(
        report.failures(),
        [FileFailure {
            file_name: "second.txt".to_owned(),
            reason: TransferFailure::Silent,
        }]
    );
    assert!(sessions.is_empty().await);
}

/// 传到一半对方出了网：连接不报断，也不再来字节。
#[tokio::test(start_paused = true)]
async fn a_sender_that_goes_quiet_mid_file_ends_the_session() {
    use futures_util::StreamExt;
    let directory = tempfile::tempdir().unwrap();
    let (sessions, [first, _], mut events) = two_file_session(directory.path()).await;
    let quiet = futures_util::stream::iter([Ok::<_, std::io::Error>("he")])
        .chain(futures_util::stream::pending());

    let (upload, report) = tokio::join!(
        sessions.upload(OWNER, &first, Body::from_stream(quiet)),
        report_of(&mut events)
    );

    assert_eq!(upload.0, StatusCode::REQUEST_TIMEOUT);
    assert_eq!(report.failures().len(), 2);
    assert!(names_in(directory.path()).is_empty());
}

/// 慢归慢，一直有动静就一直收：一个文件传了十分钟，下一个也照收。
#[tokio::test(start_paused = true)]
async fn a_slow_sender_is_waited_for() {
    let directory = tempfile::tempdir().unwrap();
    let (sessions, [first, second], mut events) = two_file_session(directory.path()).await;
    let slow = futures_util::stream::unfold("hello", |left| async move {
        let (letter, rest) = left.split_at_checked(1)?;
        tokio::time::sleep(Duration::from_secs(120)).await;
        Some((Ok::<_, std::io::Error>(letter), rest))
    });

    let (first, _) = sessions
        .upload(OWNER, &first, Body::from_stream(slow))
        .await;
    tokio::time::sleep(Duration::from_secs(120)).await;
    let (second, _) = sessions.upload(OWNER, &second, Body::from("world")).await;

    assert_eq!([first, second], [StatusCode::OK; 2]);
    assert_eq!(report_of(&mut events).await.saved_paths().len(), 2);
}
