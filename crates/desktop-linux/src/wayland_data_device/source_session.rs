use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;

const MAX_FILE_DRAG_ICON_EDGE: u32 = 512;
static NEXT_FILE_DRAG_SESSION_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaylandFileDragSourceEvent {
    Started(WaylandFileDragSessionId),
    Dropped(WaylandFileDragSessionId),
    Finished(WaylandFileDragSessionId),
    Cancelled(WaylandFileDragSessionId),
    Rejected {
        session_id: WaylandFileDragSessionId,
        details: String,
    },
}

impl WaylandFileDragSourceEvent {
    pub fn session_id(&self) -> WaylandFileDragSessionId {
        match self {
            Self::Started(session_id)
            | Self::Dropped(session_id)
            | Self::Finished(session_id)
            | Self::Cancelled(session_id)
            | Self::Rejected { session_id, .. } => *session_id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WaylandFileDragSessionId(u64);

impl WaylandFileDragSessionId {
    pub(super) fn unique() -> Self {
        Self(NEXT_FILE_DRAG_SESSION_ID.fetch_add(1, Ordering::Relaxed))
    }
}

impl fmt::Display for WaylandFileDragSessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, Clone)]
pub struct WaylandFileDragIcon {
    width: u32,
    height: u32,
    premultiplied_rgba: Vec<u8>,
}

impl WaylandFileDragIcon {
    pub fn new(
        width: u32,
        height: u32,
        premultiplied_rgba: Vec<u8>,
    ) -> Result<Self, WaylandFileDragIconError> {
        if width == 0
            || height == 0
            || width > MAX_FILE_DRAG_ICON_EDGE
            || height > MAX_FILE_DRAG_ICON_EDGE
        {
            return Err(WaylandFileDragIconError::InvalidDimensions { width, height });
        }
        let expected = width as usize * height as usize * 4;
        if premultiplied_rgba.len() != expected {
            return Err(WaylandFileDragIconError::InvalidPixelLength {
                width,
                height,
                expected,
                actual: premultiplied_rgba.len(),
            });
        }

        Ok(Self {
            width,
            height,
            premultiplied_rgba,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn premultiplied_rgba(&self) -> &[u8] {
        &self.premultiplied_rgba
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WaylandFileDragIconError {
    #[error("Wayland file drag icon dimensions {width}x{height} are outside 1..={MAX_FILE_DRAG_ICON_EDGE}")]
    InvalidDimensions { width: u32, height: u32 },
    #[error(
        "Wayland file drag icon {width}x{height} requires {expected} premultiplied RGBA bytes, received {actual}"
    )]
    InvalidPixelLength {
        width: u32,
        height: u32,
        expected: usize,
        actual: usize,
    },
}

#[derive(Debug, Error)]
pub enum WaylandDndCommandError {
    #[error("Wayland file drag requires at least one source path")]
    NoPaths,
    #[error("Wayland drag-and-drop worker is not running")]
    WorkerStopped,
}
