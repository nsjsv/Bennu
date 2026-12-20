use crate::task::{ask_window, Task};
use bennu_ui_types::window;

use crate::model::{Message, X11DndMessage};
use crate::ui_request::WindowRequest;

pub(crate) fn x11_dnd_window_handle_command(window_id: window::Id) -> Task<Message> {
    ask_window(window_id, WindowRequest::ReadScaleFactor).then(move |scale_factor| {
        ask_window(window_id, WindowRequest::ReadX11DndHandle).map(move |handle| {
            Message::X11Dnd(X11DndMessage::WindowHandleLoaded {
                handle,
                scale_factor,
            })
        })
    })
}

#[cfg(test)]
mod tests {
    
    

    

    

}
