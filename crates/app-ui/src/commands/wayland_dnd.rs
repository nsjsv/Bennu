use crate::task::Task;
use desktop_linux::WaylandWindowHandle;
use iced::window;
use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use crate::model::Message;
use crate::ui_request::WindowRequest;

pub(crate) fn wayland_dnd_window_handle_command(window_id: window::Id) -> Task<Message> {
    crate::task::ask_window(window_id, WindowRequest::ReadWaylandDndHandle)
        .map(Message::WaylandWindowHandleLoaded)
}

/// iced 外壳读这个窗口的句柄（[`WindowRequest::ReadWaylandDndHandle`]）。
pub(crate) fn wayland_dnd_window_handle(
    iced_window: &dyn window::Window,
) -> Result<Option<WaylandWindowHandle>, String> {
    let display_handle = iced_window
        .display_handle()
        .map_err(|error| format!("could not read display handle: {error}"))?
        .as_raw();
    let window_handle = iced_window
        .window_handle()
        .map_err(|error| format!("could not read window handle: {error}"))?
        .as_raw();

    match (display_handle, window_handle) {
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => {
            Ok(Some(WaylandWindowHandle::new(
                display.display.as_ptr() as usize,
                window.surface.as_ptr() as usize,
            )))
        }
        _ => Ok(None),
    }
}
