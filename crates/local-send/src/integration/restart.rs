//! 收到一半时改了设置（端口、设备名、接收目录、PIN……）：服务重启，已经放行的接着收。

use std::path::Path;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{
    files_map, free_port, meta, post, prepare_with, run_trusted_session, spawn_receive,
    start_receiver_into, upload_text, wait_for, wait_until_serving, ReceiveServer, TEST_TIMEOUT,
};
use crate::{AcceptPolicy, PrepareUploadResponse, ReceiveEvent, ReceiveReport, ReceivedOutcome};

/// 和 `ServiceHandle::restart` 一样的先后：先说换到哪个端口，再关旧的。旧的接收目录留着给还没收完的。
async fn restart(old: ReceiveServer, port: u16) -> (ReceiveServer, tempfile::TempDir) {
    let ReceiveServer {
        state,
        events,
        shutdown,
        released,
        sender,
        _dir: old_directory,
        ..
    } = old;
    state.inbox.listen_on(Some(port));
    shutdown.send(true).unwrap();
    let mut new = start_receiver_into(
        (state.inbox.clone(), events),
        "Restarted",
        port,
        released,
        crate::receive::CONFIRM_TIMEOUT,
        AcceptPolicy::AskEveryone,
        Some("4821"),
    );
    new.sender = sender;
    wait_until_serving(&new.sender.client, port, "Restarted").await;
    (new, old_directory)
}

/// 正在传的一个文件：内容一段一段给，全给完（`chunks` 丢掉）才算传完。
struct Upload {
    chunks: mpsc::Sender<Result<axum::body::Bytes, std::io::Error>>,
    response: JoinHandle<reqwest::Result<reqwest::Response>>,
}

async fn begin_upload(
    server: &ReceiveServer,
    session: &PrepareUploadResponse,
    file_id: &str,
    partial: &Path,
) -> Upload {
    let (chunks, chunk_rx) = mpsc::channel(4);
    let body = futures_util::stream::unfold(chunk_rx, |mut chunk_rx| async move {
        chunk_rx.recv().await.map(|chunk| (chunk, chunk_rx))
    });
    let path = format!(
        "/api/localsend/v2/upload?sessionId={}&fileId={file_id}&token={}",
        session.session_id, session.files[file_id],
    );
    let response = tokio::spawn(
        post(server, &path)
            .body(reqwest::Body::wrap_stream(body))
            .send(),
    );
    let upload = Upload { chunks, response };
    upload.write(b"he").await;
    tokio::time::timeout(TEST_TIMEOUT, async {
        while !partial.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    upload
}

impl Upload {
    async fn write(&self, bytes: &'static [u8]) {
        let chunk = axum::body::Bytes::from_static(bytes);
        self.chunks.send(Ok(chunk)).await.unwrap();
    }

    async fn finish(self) -> reqwest::StatusCode {
        drop(self.chunks);
        let response = tokio::time::timeout(TEST_TIMEOUT, self.response).await;
        response.unwrap().unwrap().unwrap().status()
    }
}

async fn finished(server: &mut ReceiveServer) -> ReceiveReport {
    let ReceiveEvent::ReceiveFinished { report, .. } = wait_for(&mut server.events, |event| {
        matches!(event, ReceiveEvent::ReceiveFinished { .. })
    })
    .await
    else {
        unreachable!()
    };
    report
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_transfer_goes_on_after_a_restart_on_the_same_port() {
    let (server, session) = run_trusted_session(vec![
        ("0", meta("0", "a.txt", 5)),
        ("1", meta("1", "b.txt", 5)),
    ])
    .await;
    let partial = server._dir.path().join(".a.txt.part");
    let first = begin_upload(&server, &session, "0", &partial).await;

    let port = server.port;
    let (mut server, old_directory) = restart(server, port).await;

    // 正在传的那个在旧连接上传完，后面的经新的接收端进来：都收到开始时那个目录。
    first.write(b"llo").await;
    assert_eq!(first.finish().await, 200);
    let second = upload_text(&server, &session, "1", "world").await;
    assert_eq!(second.status(), 200);
    let report = finished(&mut server).await;
    let mut saved = report.saved_paths();
    saved.sort();
    assert_eq!(
        saved,
        ["a.txt", "b.txt"].map(|name| old_directory.path().join(name))
    );
    assert_eq!(std::fs::read(&saved[0]).unwrap(), b"hello");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_transfer_can_still_be_canceled_after_a_restart() {
    let (server, session) = run_trusted_session(vec![("0", meta("0", "a.txt", 5))]).await;
    let partial = server._dir.path().join(".a.txt.part");
    let upload = begin_upload(&server, &session, "0", &partial).await;

    let port = server.port;
    let (mut server, _old_directory) = restart(server, port).await;
    server.state.inbox.cancel(session.session_id.clone()).await;

    assert_eq!(upload.finish().await, 409);
    assert!(finished(&mut server).await.canceled());
    assert!(!partial.exists());
}

/// 换了端口：正在传的那个传完，后面的再也来不了，算取消，不挂着。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn files_that_can_no_longer_arrive_do_not_keep_the_transfer_open() {
    let (server, session) = run_trusted_session(vec![
        ("0", meta("0", "a.txt", 5)),
        ("1", meta("1", "b.txt", 5)),
    ])
    .await;
    let partial = server._dir.path().join(".a.txt.part");
    let first = begin_upload(&server, &session, "0", &partial).await;

    let (mut server, _old_directory) = restart(server, free_port().await).await;
    first.write(b"llo").await;
    assert_eq!(first.finish().await, 200);

    let report = finished(&mut server).await;
    let outcome = |name: &str| {
        let file = report.files.iter().find(|file| file.file_name == name);
        file.unwrap().outcome.clone()
    };
    assert!(matches!(outcome("a.txt"), ReceivedOutcome::Saved(_)));
    assert_eq!(outcome("b.txt"), ReceivedOutcome::Canceled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_nobody_answered_is_refused_by_a_restart() {
    let mut server = spawn_receive(false, crate::receive::CONFIRM_TIMEOUT).await;
    let waiting = tokio::spawn(prepare_with(
        server.sender.client.clone(),
        server.base.clone(),
        files_map(vec![("0", meta("0", "a.txt", 5))]),
    ));
    let ReceiveEvent::IncomingRequest { session_id, .. } = server.next_event().await else {
        panic!("应先发出确认请求");
    };

    let port = server.port;
    let (mut server, _old_directory) = restart(server, port).await;

    let response = tokio::time::timeout(TEST_TIMEOUT, waiting).await;
    assert_eq!(response.unwrap().unwrap().status(), 403);
    assert!(matches!(
        server.next_event().await,
        ReceiveEvent::RequestRejected { session_id: rejected } if rejected == session_id
    ));
}
