//! 接收会话：一次接收被放行之后的全部事情——按令牌收文件、校验不符让对方重发、进度节流、对方或本机
//! 结束会话、全部到终态报结果。写到盘上哪儿、半成品怎么删归 `partial_file`。
//!
//! 常驻接收端与链接接收共用。谁能开会话（PIN、确认、随机码）归各自的入口，这里只认
//! 开会话时给的 `owner`：upload、cancel 必须来自同一个发送方（常驻接收端是握手证书
//! 指纹，链接接收是连接来源 IP）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::StatusCode;
use sha2::{Digest, Sha256};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::sync::{broadcast, mpsc, Mutex};
use tokio_util::sync::CancellationToken;

use super::destination;
use super::partial_file::PartialFile;
use super::report::ReceiveReport;
use crate::device::{FileMetadata, PrepareUploadResponse};
use crate::{LinkEvent, ReceiveEvent};

/// 进度事件的节流步长：避免逐 chunk 事件淹没 broadcast 通道。
const PROGRESS_STEP: u64 = 1024 * 1024;
/// 同一文件最多收几次（同官方 `MAX_UPLOAD_ATTEMPTS`）：校验不符的前几次回 422 让对方
/// 重发，到次数判失败。
const MAX_UPLOAD_ATTEMPTS: u8 = 3;

/// 单个接收文件的会话内状态。
#[derive(Debug)]
pub(super) struct FileSlot {
    pub(super) meta: FileMetadata,
    token: String,
    /// 已经开始过几次上传：校验不符时据此决定还让不让重传。
    attempts: u8,
    pub(super) outcome: SlotOutcome,
}

/// 文件槽走到哪了：收好的落在哪、失败的原因随结果上报。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SlotOutcome {
    Pending,
    /// 有一次上传正在收：同一个文件同时只收一份。
    Receiving,
    Done(PathBuf),
    Failed(&'static str),
}

/// 一次发送从哪儿来、收到哪儿：开会话时定下，之后改了设置也不变。
pub(crate) struct Arrival<'a> {
    pub(crate) owner: &'a str,
    /// 从哪个端口进来的：它关了，剩下的文件就来不了。
    pub(crate) port: u16,
    pub(crate) download_dir: &'a Path,
}

#[derive(Debug)]
struct Session {
    owner: String,
    port: u16,
    download_dir: PathBuf,
    files: HashMap<String, FileSlot>,
    /// 这次发送里每个顶层文件夹实际落到的目录（同名的已改名）。
    folders: HashMap<String, PathBuf>,
    /// 会话被结束（对方取消或本机取消）时触发：正在写的上传立刻停下。
    ended: CancellationToken,
}

/// 会话的进度与结果发到哪：两个入口各有自己的事件通道。
pub(crate) enum SessionEvents {
    Inbox(mpsc::Sender<ReceiveEvent>),
    Link(broadcast::Sender<LinkEvent>),
}

impl SessionEvents {
    fn progress(&self, session_id: &str, file_id: &str, received: u64) {
        match self {
            Self::Inbox(events) => {
                if let Ok(permit) = events.try_reserve() {
                    permit.send(ReceiveEvent::ReceiveProgress {
                        session_id: session_id.to_owned(),
                        file_id: file_id.to_owned(),
                        received,
                    });
                }
            }
            Self::Link(events) => {
                let _ = events.send(LinkEvent::Progress {
                    session_id: session_id.to_owned(),
                    file_id: file_id.to_owned(),
                    received,
                });
            }
        }
    }

    async fn finished(&self, session_id: &str, report: ReceiveReport) {
        let session_id = session_id.to_owned();
        match self {
            Self::Inbox(events) => {
                deliver_result(events, ReceiveEvent::ReceiveFinished { session_id, report }).await;
            }
            Self::Link(events) => {
                let _ = events.send(LinkEvent::Finished { session_id, report });
            }
        }
    }
}

/// 结果只来一次：队列满时另起一个任务等空位，发起它的请求被丢掉也照样送到。
async fn deliver_result(events: &mpsc::Sender<ReceiveEvent>, result: ReceiveEvent) {
    use mpsc::error::TrySendError;

    let result = match events.try_send(result) {
        Ok(()) | Err(TrySendError::Closed(_)) => return,
        Err(TrySendError::Full(result)) => result,
    };
    let events = events.clone();
    tokio::spawn(async move {
        if let Ok(permit) = events.reserve().await {
            permit.send(result);
        }
    })
    .await
    .expect("交付结果的任务不由请求取消");
}

pub(crate) struct ReceiveSessions {
    sessions: Mutex<HashMap<String, Session>>,
    events: SessionEvents,
}

#[derive(serde::Deserialize)]
pub(crate) struct UploadQuery {
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(rename = "fileId")]
    file_id: String,
    token: String,
}

#[derive(serde::Deserialize)]
pub(crate) struct CancelQuery {
    #[serde(rename = "sessionId")]
    pub(crate) session_id: String,
}

impl ReceiveSessions {
    pub(crate) fn new(events: SessionEvents) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            events,
        }
    }

    /// 开一次会话：每个 fileId 发一个上传令牌（放行的唯一路径）。
    pub(crate) async fn open(
        &self,
        session_id: &str,
        arrival: Arrival<'_>,
        files: &HashMap<String, FileMetadata>,
    ) -> PrepareUploadResponse {
        let mut tokens = HashMap::new();
        let mut slots = HashMap::new();
        for (file_id, meta) in files {
            let token = crate::random_id();
            tokens.insert(file_id.clone(), token.clone());
            slots.insert(
                file_id.clone(),
                FileSlot {
                    meta: meta.clone(),
                    token,
                    attempts: 0,
                    outcome: SlotOutcome::Pending,
                },
            );
        }
        self.sessions.lock().await.insert(
            session_id.to_owned(),
            Session {
                owner: arrival.owner.to_owned(),
                port: arrival.port,
                download_dir: arrival.download_dir.to_owned(),
                files: slots,
                folders: HashMap::new(),
                ended: CancellationToken::new(),
            },
        );
        PrepareUploadResponse {
            session_id: session_id.to_owned(),
            files: tokens,
        }
    }

    pub(crate) async fn upload(
        &self,
        owner: &str,
        query: &UploadQuery,
        body: Body,
    ) -> (StatusCode, String) {
        let (meta, attempts, ended) = {
            let mut sessions = self.sessions.lock().await;
            // 别的发送方拿着令牌也不行；与未知会话同一回应，不告诉探测者会话存在。
            let Some(session) = sessions
                .get_mut(&query.session_id)
                .filter(|session| session.owner == owner)
            else {
                return (StatusCode::FORBIDDEN, "unknown session".to_string());
            };
            let Some(slot) = session.files.get_mut(&query.file_id) else {
                return (StatusCode::FORBIDDEN, "unknown fileId".to_string());
            };
            if slot.token != query.token {
                return (StatusCode::FORBIDDEN, "invalid token".to_string());
            }
            match slot.outcome {
                SlotOutcome::Pending => {
                    slot.attempts += 1;
                    slot.outcome = SlotOutcome::Receiving;
                    (slot.meta.clone(), slot.attempts, session.ended.clone())
                }
                SlotOutcome::Receiving => {
                    return (
                        StatusCode::CONFLICT,
                        "file is already being received".to_string(),
                    )
                }
                // 重复上传同一 fileId：令牌有效但槽位已终态，拒绝重放。
                SlotOutcome::Done(_) | SlotOutcome::Failed(_) => {
                    return (StatusCode::CONFLICT, "file already finalized".to_string())
                }
            }
        };

        match self.receive_file(query, body, &meta, &ended).await {
            Ok(()) => {
                self.events
                    .progress(&query.session_id, &query.file_id, meta.size);
                self.finish_if_complete(&query.session_id).await;
                (StatusCode::OK, "ok".to_string())
            }
            Err(failure @ ReceiveFailure::SessionEnded) => failure.response(),
            // 协议 v2.2：声明了 sha256 但不匹配 → 422。还没到次数：槽退回待收，让对方重发。
            Err(failure @ ReceiveFailure::ChecksumMismatch) if attempts < MAX_UPLOAD_ATTEMPTS => {
                self.settle_slot(query, SlotOutcome::Pending).await;
                failure.response()
            }
            Err(failure) => {
                self.settle_slot(query, SlotOutcome::Failed(failure.reason()))
                    .await;
                self.finish_if_complete(&query.session_id).await;
                failure.response()
            }
        }
    }

    /// 收下一个文件，放到它的正式名字上。没收成的半截随 `PartialFile` 一起删掉。
    async fn receive_file(
        &self,
        query: &UploadQuery,
        body: Body,
        meta: &FileMetadata,
        ended: &CancellationToken,
    ) -> Result<(), ReceiveFailure> {
        let segments = destination::file_name_segments(&meta.file_name)
            .ok_or(ReceiveFailure::InvalidFileName)?;
        let (file_name, directories) = segments
            .split_last()
            .expect("file_name_segments never returns an empty list");
        let directory = {
            // 在会话锁内定，同一次发送的同一个文件夹只改一次名。
            let mut sessions = self.sessions.lock().await;
            let session = sessions
                .get_mut(&query.session_id)
                .ok_or(ReceiveFailure::SessionEnded)?;
            destination::resolve_directory(&session.download_dir, &mut session.folders, directories)
                .await
                .map_err(ReceiveFailure::CreateFile)?
        };
        let (partial, mut file) = PartialFile::create(&directory, file_name)
            .await
            .map_err(ReceiveFailure::CreateFile)?;
        write_body(&mut file, body, meta, ended, |received| {
            self.events
                .progress(&query.session_id, &query.file_id, received);
        })
        .await?;

        // 收完之前会话被结束了就不能报成功：在会话锁内换成正式名。
        let mut sessions = self.sessions.lock().await;
        let slot = sessions
            .get_mut(&query.session_id)
            .and_then(|session| session.files.get_mut(&query.file_id))
            .ok_or(ReceiveFailure::SessionEnded)?;
        slot.outcome = SlotOutcome::Done(
            partial
                .publish()
                .await
                .map_err(ReceiveFailure::CreateFile)?,
        );
        Ok(())
    }

    /// 对方取消：只有开会话的那个发送方能取消。
    pub(crate) async fn cancel_from(&self, owner: &str, session_id: &str) -> StatusCode {
        let owned = self
            .sessions
            .lock()
            .await
            .get(session_id)
            .is_some_and(|session| session.owner == owner);
        if !owned {
            return StatusCode::FORBIDDEN;
        }
        self.end_session(session_id).await;
        StatusCode::OK
    }

    /// 结束一次会话（对方取消、本机取消共用）：正在写的上传停下、自己删掉半成品，没收完的算取消，
    /// 收完的留着；报结果。会话不在了返回 false。
    pub(crate) async fn end_session(&self, session_id: &str) -> bool {
        let Some(session) = self.sessions.lock().await.remove(session_id) else {
            return false;
        };
        session.ended.cancel();
        self.events
            .finished(session_id, ReceiveReport::of(session.files.values()))
            .await;
        true
    }

    /// 结束从这个端口进来、还开着的会话。
    pub(crate) async fn end_opened_on(&self, port: u16) {
        let session_ids: Vec<String> = self
            .sessions
            .lock()
            .await
            .iter()
            .filter(|(_, session)| session.port == port)
            .map(|(session_id, _)| session_id.clone())
            .collect();
        for session_id in session_ids {
            self.end_session(&session_id).await;
        }
    }

    pub(crate) async fn is_empty(&self) -> bool {
        self.sessions.lock().await.is_empty()
    }

    async fn settle_slot(&self, query: &UploadQuery, outcome: SlotOutcome) {
        let mut sessions = self.sessions.lock().await;
        if let Some(slot) = sessions
            .get_mut(&query.session_id)
            .and_then(|session| session.files.get_mut(&query.file_id))
        {
            slot.outcome = outcome;
        }
    }

    /// 会话所有文件槽到达终态后：报结果并移除会话（只报一次）。
    async fn finish_if_complete(&self, session_id: &str) {
        let session =
            {
                let mut sessions = self.sessions.lock().await;
                let Some(session) = sessions.get(session_id) else {
                    return;
                };
                if session.files.values().any(|slot| {
                    matches!(slot.outcome, SlotOutcome::Pending | SlotOutcome::Receiving)
                }) {
                    return;
                }
                sessions.remove(session_id).expect("持锁期间会话仍在表中")
            };
        self.events
            .finished(session_id, ReceiveReport::of(session.files.values()))
            .await;
    }
}

/// 流式写盘 + 可选 sha256 校验 + 节流进度事件。
async fn write_body(
    file: &mut File,
    body: Body,
    meta: &FileMetadata,
    ended: &CancellationToken,
    progress: impl Fn(u64),
) -> Result<(), ReceiveFailure> {
    let mut hasher = meta.sha256.as_ref().map(|_| Sha256::new());
    let mut received = 0u64;
    let mut last_emitted = received;
    // futures-util StreamExt：axum 的 BodyDataStream 走 futures Stream 接口。
    use futures_util::StreamExt;
    let mut body = body.into_data_stream();
    loop {
        let chunk = tokio::select! {
            chunk = body.next() => chunk,
            () = ended.cancelled() => return Err(ReceiveFailure::SessionEnded),
        };
        let Some(chunk) = chunk else {
            break;
        };
        // 传到一半断了：这个文件收不成，不留着等重发。
        let chunk = chunk.map_err(ReceiveFailure::Aborted)?;
        // 超出声明大小的部分不落盘：声明 10 字节的文件，对方不能先往下载目录里写几个 G。
        if chunk.len() as u64 > meta.size - received {
            return Err(ReceiveFailure::SizeMismatch(meta.size));
        }
        file.write_all(&chunk)
            .await
            .map_err(ReceiveFailure::Write)?;
        if let Some(hasher) = hasher.as_mut() {
            hasher.update(&chunk);
        }
        received += chunk.len() as u64;
        if received - last_emitted >= PROGRESS_STEP {
            last_emitted = received;
            progress(received);
        }
    }
    if received != meta.size {
        return Err(ReceiveFailure::SizeMismatch(meta.size));
    }
    // 写入经 tokio 的后台缓冲，磁盘错误可能到这里才冒出来；没落盘就不能报接收成功。
    file.sync_data().await.map_err(ReceiveFailure::Write)?;
    if let (Some(expected), Some(hasher)) = (&meta.sha256, hasher) {
        if !format!("{:x}", hasher.finalize()).eq_ignore_ascii_case(expected) {
            return Err(ReceiveFailure::ChecksumMismatch);
        }
    }
    Ok(())
}

/// 一个文件没收成的原因。
#[derive(Debug)]
enum ReceiveFailure {
    SessionEnded,
    InvalidFileName,
    CreateFile(std::io::Error),
    Aborted(axum::Error),
    SizeMismatch(u64),
    Write(std::io::Error),
    ChecksumMismatch,
}

impl ReceiveFailure {
    /// 随结果上报、写进传输记录的英文原因。
    fn reason(&self) -> &'static str {
        match self {
            Self::SessionEnded => "the session has ended",
            Self::InvalidFileName => "invalid file name",
            Self::CreateFile(_) => "cannot create file",
            Self::Aborted(_) => "upload aborted",
            Self::SizeMismatch(_) => "size mismatch",
            Self::Write(_) => "write failed",
            Self::ChecksumMismatch => "checksum mismatch",
        }
    }

    /// 回给发送方的。
    fn response(&self) -> (StatusCode, String) {
        let reason = self.reason();
        match self {
            Self::SessionEnded => (StatusCode::CONFLICT, reason.to_owned()),
            Self::InvalidFileName => (StatusCode::BAD_REQUEST, reason.to_owned()),
            Self::ChecksumMismatch => (StatusCode::UNPROCESSABLE_ENTITY, reason.to_owned()),
            Self::Aborted(error) => (StatusCode::BAD_REQUEST, format!("{reason}: {error}")),
            Self::SizeMismatch(expected) => (
                StatusCode::BAD_REQUEST,
                format!("{reason}: expected {expected} bytes"),
            ),
            Self::CreateFile(error) | Self::Write(error) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("{reason}: {error}"),
            ),
        }
    }
}

#[cfg(test)]
mod tests;
