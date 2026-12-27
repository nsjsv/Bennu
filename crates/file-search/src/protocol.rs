//! 搜索服务的线协议：帧格式与客户端调用。socket 绑定、会话和查询校验等服务端部分
//! 在 file-search-daemon；两端共用同一份帧读写，主程序的测试也用它模拟服务端。

use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio_util::sync::CancellationToken;

use crate::error::{SearchError, SearchResult};
use crate::model::{
    BusiestDirectories, KnownTags, SearchOrder, SearchPathConfigurationStatus, SearchQuery,
    SearchResultBatch, SearchServiceEvent, SearchServiceRequest, SearchServiceStatus,
    SearchSortDirection, SearchSortField, TagFilter, MAX_QUERY_RESULTS,
};
use crate::{SearchPathPreferences, VersionedSearchPathPreferences};

pub const MAX_REQUEST_FRAME_BYTES: u32 = 64 * 1024;
const MAX_EVENT_FRAME_BYTES: u32 = 2_500_000;

pub fn default_socket_path() -> SearchResult<PathBuf> {
    crate::runtime_identity::SearchRuntimeIdentity::from_environment()
        .map(crate::runtime_identity::SearchRuntimeIdentity::socket_path)
}

pub async fn search_via_socket(
    socket_path: &Path,
    query: SearchQuery,
) -> SearchResult<SearchResultBatch> {
    search_via_socket_with_cancellation(socket_path, query, CancellationToken::new()).await
}

pub async fn search_via_socket_with_cancellation(
    socket_path: &Path,
    query: SearchQuery,
    cancellation: CancellationToken,
) -> SearchResult<SearchResultBatch> {
    let mut stream = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(SearchError::Cancelled),
        stream = UnixStream::connect(socket_path) => stream?,
    };
    let search_request = SearchServiceRequest::Search(Box::new(query.clone()));
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(SearchError::Cancelled),
        outcome = write_service_request(&mut stream, &search_request) => outcome?,
    }
    loop {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            event = read_service_event(&mut stream) => match event? {
                SearchServiceEvent::Results(batch) if batch.query_id == query.query_id => {
                    return Ok(batch);
                }
                SearchServiceEvent::SearchFailed { query_id, failure }
                    if query_id == query.query_id =>
                {
                    return Err(SearchError::SearchFailed { query_id, failure });
                }
                _ => {}
            }
        }
    }

    write_service_request(
        &mut stream,
        &SearchServiceRequest::Cancel {
            query_id: query.query_id,
        },
    )
    .await?;
    loop {
        match read_service_event(&mut stream).await? {
            SearchServiceEvent::Cancelled { query_id } if query_id == query.query_id => {
                return Err(SearchError::Cancelled);
            }
            SearchServiceEvent::Results(batch) if batch.query_id == query.query_id => {
                return Ok(batch);
            }
            SearchServiceEvent::SearchFailed { query_id, failure }
                if query_id == query.query_id =>
            {
                return Err(SearchError::SearchFailed { query_id, failure });
            }
            _ => {}
        }
    }
}

pub async fn status_via_socket(socket_path: &Path) -> SearchResult<SearchServiceStatus> {
    let mut stream = UnixStream::connect(socket_path).await?;
    write_service_request(&mut stream, &SearchServiceRequest::Status).await?;
    loop {
        if let SearchServiceEvent::Status(status) = read_service_event(&mut stream).await? {
            return Ok(status);
        }
    }
}

pub async fn busiest_directories_via_socket(
    socket_path: &Path,
) -> SearchResult<BusiestDirectories> {
    let mut stream = UnixStream::connect(socket_path).await?;
    write_service_request(&mut stream, &SearchServiceRequest::BusiestDirectories).await?;
    loop {
        if let SearchServiceEvent::BusiestDirectories(busiest) =
            read_service_event(&mut stream).await?
        {
            return Ok(busiest);
        }
    }
}

pub async fn path_configuration_via_socket(
    socket_path: &Path,
) -> SearchResult<(
    VersionedSearchPathPreferences,
    SearchPathConfigurationStatus,
)> {
    let mut stream = UnixStream::connect(socket_path).await?;
    write_service_request(&mut stream, &SearchServiceRequest::GetPathConfiguration).await?;
    loop {
        match read_service_event(&mut stream).await? {
            SearchServiceEvent::PathConfiguration {
                configuration,
                status,
            } => return Ok((configuration, status)),
            SearchServiceEvent::PathConfigurationFailed { failure, status: _ } => {
                return Err(SearchError::InvalidConfiguration(failure.to_string()));
            }
            _ => {}
        }
    }
}

pub async fn configure_path_preferences_via_socket(
    socket_path: &Path,
    expected_revision: u64,
    preferences: SearchPathPreferences,
) -> SearchResult<(
    VersionedSearchPathPreferences,
    SearchPathConfigurationStatus,
)> {
    let mut stream = UnixStream::connect(socket_path).await?;
    write_service_request(
        &mut stream,
        &SearchServiceRequest::ConfigurePathPreferences {
            expected_revision,
            preferences,
        },
    )
    .await?;
    loop {
        match read_service_event(&mut stream).await? {
            SearchServiceEvent::PathConfiguration {
                configuration,
                status,
            } => return Ok((configuration, status)),
            SearchServiceEvent::PathConfigurationFailed { failure, status: _ } => {
                return Err(SearchError::InvalidConfiguration(failure.to_string()));
            }
            _ => {}
        }
    }
}

/// 客户端用版本握手识别并退休旧应用遗留的 daemon。
pub async fn version_via_socket(socket_path: &Path) -> SearchResult<(u32, String)> {
    let mut stream = UnixStream::connect(socket_path).await?;
    write_service_request(&mut stream, &SearchServiceRequest::Version).await?;
    loop {
        if let SearchServiceEvent::Version { protocol, build } =
            read_service_event(&mut stream).await?
        {
            return Ok((protocol, build));
        }
    }
}

/// 告诉服务这些路径刚被改过（见 [`SearchServiceRequest::PathsChanged`]），不等回复。
/// 路径按字节编码，一个字节最多占四个字符；多了就分几帧，每帧都在请求上限以内。
pub async fn report_changed_paths_via_socket(
    socket_path: &Path,
    paths: Vec<PathBuf>,
) -> SearchResult<()> {
    let mut stream = UnixStream::connect(socket_path).await?;
    for paths in changed_path_frames(paths) {
        write_service_request(&mut stream, &SearchServiceRequest::PathsChanged { paths }).await?;
    }
    Ok(())
}

/// 索引里带着这一支标签的全部文件和文件夹。按名字排：顺序在服务里定格，一页页翻的时候有文件变了也不漏、不重。
pub async fn tagged_paths_via_socket(
    socket_path: &Path,
    filter: TagFilter,
) -> SearchResult<Vec<PathBuf>> {
    let mut query = SearchQuery::global(0, "");
    query.filters.tags = filter.into();
    query.limit = MAX_QUERY_RESULTS;
    query.order = SearchOrder::Field {
        field: SearchSortField::Name,
        direction: SearchSortDirection::Ascending,
        directories_first: false,
    };
    let mut paths = Vec::new();
    loop {
        let batch = search_via_socket(socket_path, query.clone()).await?;
        paths.extend(batch.hits.into_iter().map(|hit| hit.path));
        match batch.next_cursor {
            Some(cursor) => query.cursor = Some(cursor),
            None => return Ok(paths),
        }
    }
}

/// 留出请求外壳的余量；每条路径另算编码的外壳。
const CHANGED_PATH_FRAME_BUDGET: usize = MAX_REQUEST_FRAME_BYTES as usize - 256;
const ENCODED_PATH_OVERHEAD: usize = 64;

fn changed_path_frames(paths: Vec<PathBuf>) -> Vec<Vec<PathBuf>> {
    let mut frames: Vec<Vec<PathBuf>> = Vec::new();
    let mut frame_bytes = 0;
    for path in paths {
        let encoded = path.as_os_str().len() * 4 + ENCODED_PATH_OVERHEAD;
        match frames.last_mut() {
            Some(frame) if frame_bytes + encoded <= CHANGED_PATH_FRAME_BUDGET => {
                frame_bytes += encoded;
                frame.push(path);
            }
            _ => {
                frame_bytes = encoded;
                frames.push(vec![path]);
            }
        }
    }
    frames
}

/// 订阅已知标签的连接。服务在标签、个数变了的时候才发，没变化时连接一直空着。
pub struct KnownTagsWatch {
    stream: UnixStream,
}

impl KnownTagsWatch {
    pub async fn connect(socket_path: &Path) -> SearchResult<Self> {
        let mut stream = UnixStream::connect(socket_path).await?;
        write_service_request(&mut stream, &SearchServiceRequest::WatchTags).await?;
        Ok(Self { stream })
    }

    /// 等下一份已知标签。服务退出或重启时返回错误，调用方隔一会儿重连。
    pub async fn next(&mut self) -> SearchResult<KnownTags> {
        loop {
            if let SearchServiceEvent::KnownTags(known) =
                read_service_event(&mut self.stream).await?
            {
                return Ok(known);
            }
        }
    }
}

/// socket 不存在或拒绝连接表示没有 daemon 正在监听；其它连接错误必须保留。
pub async fn shutdown_via_socket(socket_path: &Path) -> SearchResult<()> {
    let stream = match UnixStream::connect(socket_path).await {
        Ok(stream) => stream,
        Err(source)
            if matches!(
                source.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(());
        }
        Err(source) => return Err(source.into()),
    };
    shutdown_connected_service(stream).await
}

pub async fn shutdown_connected_service(mut stream: UnixStream) -> SearchResult<()> {
    write_service_request(&mut stream, &SearchServiceRequest::Shutdown).await?;
    // server 在自有资源清理完成后才关闭连接，EOF 因而是可等待的完成边界。
    let mut buffer = [0_u8; 1];
    let _ = stream.read(&mut buffer).await;
    Ok(())
}

pub async fn read_service_request(
    reader: &mut (impl AsyncRead + Unpin),
) -> SearchResult<SearchServiceRequest> {
    read_frame(reader, MAX_REQUEST_FRAME_BYTES).await
}

pub async fn write_service_request(
    writer: &mut (impl AsyncWrite + Unpin),
    request: &SearchServiceRequest,
) -> SearchResult<()> {
    write_frame(writer, request, MAX_REQUEST_FRAME_BYTES).await
}

pub async fn read_service_event(
    reader: &mut (impl AsyncRead + Unpin),
) -> SearchResult<SearchServiceEvent> {
    read_frame(reader, MAX_EVENT_FRAME_BYTES).await
}

pub async fn write_service_event(
    writer: &mut (impl AsyncWrite + Unpin),
    event: &SearchServiceEvent,
) -> SearchResult<()> {
    write_frame(writer, event, MAX_EVENT_FRAME_BYTES).await
}

async fn read_frame<T: DeserializeOwned>(
    reader: &mut (impl AsyncRead + Unpin),
    max_frame_bytes: u32,
) -> SearchResult<T> {
    let len = reader.read_u32().await?;
    if len > max_frame_bytes {
        return Err(SearchError::ProtocolFrameTooLarge(len));
    }
    let mut bytes = vec![0; len as usize];
    reader.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

async fn write_frame<T: Serialize>(
    writer: &mut (impl AsyncWrite + Unpin),
    value: &T,
    max_frame_bytes: u32,
) -> SearchResult<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > max_frame_bytes as usize {
        return Err(SearchError::ProtocolFrameTooLarge(bytes.len() as u32));
    }
    writer.write_u32(bytes.len() as u32).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 最长的路径、每个字节都编成三位数：每帧照样在请求上限以内，路径一条不少、顺序不变。
    #[test]
    fn changed_paths_are_split_into_frames_within_the_request_limit() {
        use std::os::unix::ffi::OsStringExt;
        let paths = (0..200)
            .map(|index| {
                let mut bytes = format!("/{index}/").into_bytes();
                bytes.resize(4096, 0xFF);
                PathBuf::from(std::ffi::OsString::from_vec(bytes))
            })
            .collect::<Vec<_>>();

        let frames = changed_path_frames(paths.clone());

        assert!(frames.len() > 1);
        for frame in &frames {
            let request = SearchServiceRequest::PathsChanged {
                paths: frame.clone(),
            };
            let encoded = serde_json::to_vec(&request).unwrap();
            assert!(encoded.len() <= MAX_REQUEST_FRAME_BYTES as usize);
        }
        assert_eq!(frames.concat(), paths);
    }
}
