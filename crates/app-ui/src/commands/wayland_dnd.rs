use crate::task::Task;
use iced::window;

use crate::model::Message;
use crate::ui_request::WindowRequest;

pub(crate) fn wayland_dnd_window_handle_command(window_id: window::Id) -> Task<Message> {
    crate::task::ask_window(window_id, WindowRequest::ReadWaylandDndHandle)
        .map(Message::WaylandWindowHandleLoaded)
}

