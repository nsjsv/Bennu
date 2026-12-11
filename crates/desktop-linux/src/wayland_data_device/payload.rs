use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use smithay_client_toolkit::data_device_manager::WritePipe;
use smithay_client_toolkit::reexports::calloop::{LoopHandle, PostAction};
use wayland_client::protocol::wl_data_device_manager::DndAction;

use super::{
    WaylandDndDropOrigin, WaylandDndError, WaylandFileDragSessionId, INTERNAL_FILE_DRAG_MIME,
    URI_LIST_MIME,
};
use crate::dropped_content::{DropAcceptance, DropReading};
use crate::file_clipboard::serialize_file_uri_list;

pub(super) struct DragPayload {
    /// 接收方每要一次就写一份；写是分段等可写的，各份共用这一个。
    uri_list: Arc<[u8]>,
}

impl DragPayload {
    pub(super) fn new(paths: &[PathBuf]) -> Self {
        let uri_list = serialize_file_uri_list(paths);
        Self {
            uri_list: if uri_list.is_empty() {
                Arc::from([].as_slice())
            } else {
                format!("{}\r\n", uri_list.replace('\n', "\r\n"))
                    .into_bytes()
                    .into()
            },
        }
    }

    pub(super) fn for_mime(&self, mime: &str) -> Option<Arc<[u8]>> {
        match mime {
            INTERNAL_FILE_DRAG_MIME
            | URI_LIST_MIME
            | "text/plain;charset=utf-8"
            | "UTF8_STRING"
            | "text/plain" => Some(self.uri_list.clone()),
            _ => None,
        }
    }
}

/// 把拖出去的、剪贴板里的内容写给接收方：管道设成不阻塞，可写时写一段，写完关掉。一口气写完会卡住
/// 线程：拖到自己窗口里、读自己放的剪贴板时读的那头也在这个线程的事件循环里，内容超过管道容量就永远
/// 写不完；线程卡住了，关窗时等它退出也跟着卡住。
pub(super) fn send_when_writable<State>(
    loop_handle: &LoopHandle<'static, State>,
    pipe: WritePipe,
    payload: Arc<[u8]>,
) {
    if let Err(error) = rustix::io::ioctl_fionbio(&pipe, true) {
        tracing::debug!(%error, "could not make the Wayland drag payload pipe non-blocking");
        return;
    }
    let mut written = 0;
    let registered = loop_handle.insert_source(pipe, move |_, file, _| {
        // 只往里写，不换掉也不关这个文件：它归事件源管，写完由事件源关。
        let file = unsafe { file.get_mut() };
        while written < payload.len() {
            match file.write(&payload[written..]) {
                Ok(0) => break,
                Ok(count) => written += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    return PostAction::Continue;
                }
                // 接收方关了管道：这次它不要了。
                Err(_) => break,
            }
        }
        PostAction::Remove
    });
    if let Err(error) = registered {
        tracing::debug!(%error, "could not wait to write the Wayland drag payload");
    }
}

pub(super) fn drop_origin_for_mime(
    mime_type: &str,
    source_session_id: Option<WaylandFileDragSessionId>,
) -> Result<WaylandDndDropOrigin, WaylandDndError> {
    if mime_type == INTERNAL_FILE_DRAG_MIME {
        source_session_id
            .map(WaylandDndDropOrigin::Internal)
            .ok_or(WaylandDndError::InternalDropSessionUnavailable)
    } else {
        Ok(WaylandDndDropOrigin::External)
    }
}

pub(super) fn negotiated_drop_action(mime_type: &str) -> DndAction {
    if mime_type == INTERNAL_FILE_DRAG_MIME {
        DndAction::Move
    } else {
        DndAction::Copy
    }
}

/// 这次拖放收得下时，先读哪种格式、之后怎么读（见 `DropReading`）。
/// 内部格式只在本进程正拖着（`own_drag`）时认：别的进程（另一个窗口）给的内部格式对不上本进程的
/// 拖动会话，按它同时给的文件列表收。
pub(super) fn start_drop_reading(
    mime_types: &[String],
    own_drag: Option<WaylandFileDragSessionId>,
    acceptance: DropAcceptance,
) -> Option<(DropReading, String)> {
    let internal_mime = own_drag.map_or("", |_| INTERNAL_FILE_DRAG_MIME);
    DropReading::start(mime_types, internal_mime, acceptance)
}
