use std::path::PathBuf;

use wayland_client::protocol::wl_data_device_manager::DndAction;

use super::{
    WaylandDndDropOrigin, WaylandDndError, WaylandFileDragSessionId, INTERNAL_FILE_DRAG_MIME,
    URI_LIST_MIME,
};
use crate::dropped_content::DropReading;
use crate::file_clipboard::serialize_file_uri_list;

pub(super) struct DragPayload {
    uri_list: String,
}

impl DragPayload {
    pub(super) fn new(paths: &[PathBuf]) -> Self {
        let uri_list = serialize_file_uri_list(paths);
        Self {
            uri_list: if uri_list.is_empty() {
                String::new()
            } else {
                format!("{}\r\n", uri_list.replace('\n', "\r\n"))
            },
        }
    }

    pub(super) fn for_mime(&self, mime: &str) -> Option<&str> {
        match mime {
            INTERNAL_FILE_DRAG_MIME
            | URI_LIST_MIME
            | "text/plain;charset=utf-8"
            | "UTF8_STRING"
            | "text/plain" => Some(&self.uri_list),
            _ => None,
        }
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
pub(super) fn start_drop_reading(mime_types: &[String]) -> Option<(DropReading, String)> {
    DropReading::start(mime_types, INTERNAL_FILE_DRAG_MIME)
}
