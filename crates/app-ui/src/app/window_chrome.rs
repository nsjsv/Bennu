use iced::window;
use crate::task::{ask_window, Task, UiTask};

use super::FileBrowser;
use crate::model::{Message, WindowFrameState};
use crate::ui_request::WindowRequest;

impl FileBrowser {
    pub(crate) fn main_window_id(&self) -> window::Id {
        self.main_window
    }

    pub(crate) fn window_frame_state(&self, window: window::Id) -> WindowFrameState {
        if self.maximized_windows.contains(&window) {
            WindowFrameState::Maximized
        } else {
            WindowFrameState::Restored
        }
    }

    fn application_window_is_open(&self, window: window::Id) -> bool {
        self.application_shutdown_phase.is_running()
            && (window == self.main_window || self.is_preview_window(window))
    }

    pub(super) fn minimize_window(&self, window: window::Id) -> Task<Message> {
        Task::window(window, WindowRequest::Minimize)
    }

    pub(super) fn toggle_window_maximized(&self, window: window::Id) -> Task<Message> {
        Task::window(window, WindowRequest::ToggleMaximized)
            .chain(self.observe_window_maximized(window))
    }

    pub(super) fn observe_window_maximized(&self, window: window::Id) -> Task<Message> {
        ask_window(window, WindowRequest::ReadMaximized).map(move |is_maximized| {
            let frame_state = if is_maximized {
                WindowFrameState::Maximized
            } else {
                WindowFrameState::Restored
            };
            Message::WindowMaximizedObserved(window, frame_state)
        })
    }

    pub(super) fn accept_window_maximized_observation(
        &mut self,
        window: window::Id,
        frame_state: WindowFrameState,
    ) -> Task<Message> {
        if !self.application_window_is_open(window) {
            return Task::none();
        }
        match frame_state {
            WindowFrameState::Restored => {
                self.maximized_windows.remove(&window);
            }
            WindowFrameState::Maximized => {
                self.maximized_windows.insert(window);
            }
        }
        Task::none()
    }

    pub(super) fn start_window_drag(&self, window: window::Id) -> Task<Message> {
        Task::window(window, WindowRequest::Drag)
    }

    pub(super) fn start_window_resize(
        &self,
        window: window::Id,
        direction: window::Direction,
    ) -> Task<Message> {
        match self.window_frame_state(window) {
            WindowFrameState::Restored => {
                Task::window(window, WindowRequest::DragResize(direction))
            }
            WindowFrameState::Maximized => Task::none(),
        }
    }
}

#[cfg(test)]
#[path = "window_chrome_tests.rs"]
mod tests;
