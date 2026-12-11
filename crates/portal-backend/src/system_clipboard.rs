//! iced 的输入框在 Wayland 上读写剪贴板、主选区，借这个进程唯一的数据设备（见 `WaylandDataDevice`
//! 为什么只能有一个）。

use std::ffi::c_void;
use std::ptr::NonNull;

use desktop_linux::{SelectionContent, SelectionTarget, WaylandDataDevice};
use iced_winit::clipboard::SystemClipboard;
use iced_winit::core::clipboard::Kind;

/// 在起 iced 之前调：第一个 Wayland 窗口建好、第一次提交之前连上数据设备。
pub(crate) fn use_wayland_data_device() {
    iced_winit::clipboard::use_system_clipboard(connect);
}

fn connect(display: NonNull<c_void>) -> Option<Box<dyn SystemClipboard>> {
    match WaylandDataDevice::connect(display.as_ptr() as usize) {
        Ok(device) => Some(Box::new(IcedClipboard(device))),
        Err(error) => {
            tracing::warn!(%error, "the Wayland clipboard is not available");
            None
        }
    }
}

struct IcedClipboard(WaylandDataDevice);

impl SystemClipboard for IcedClipboard {
    fn read(&self, kind: Kind) -> Option<String> {
        self.0.read_text_now(selection_target(kind))
    }

    fn write(&mut self, kind: Kind, contents: String) {
        if let Err(error) = self
            .0
            .write_selection(selection_target(kind), SelectionContent::text(contents))
        {
            tracing::warn!(%error, "could not put text on the Wayland clipboard");
        }
    }
}

fn selection_target(kind: Kind) -> SelectionTarget {
    match kind {
        Kind::Standard => SelectionTarget::Clipboard,
        Kind::Primary => SelectionTarget::Primary,
    }
}
