//! iced 外壳怎么做门户要窗口做的事（[`crate::task::PortalRequest`]）：输入框按会话的请求路径和是哪个框找到 iced
//! 的控件编号，窗口操作翻成 iced 的。iced 删掉时整个删。

use futures::channel::oneshot;
use iced::advanced::widget::operation::{Focusable, Operation, Outcome};
use iced::{window, Rectangle, Task};

use crate::task::{PortalField, TextSelection, WindowAction};
use crate::view;

/// 会话 `request_path` 的输入框 `field` 在 iced 里的编号。
pub(crate) fn input_id(request_path: &str, field: PortalField) -> iced::widget::Id {
    match field {
        PortalField::Address => view::address_input_id(request_path),
        PortalField::Search => view::search_input_id(request_path),
        PortalField::Rename => view::rename_input_id(request_path),
        PortalField::NewFolderName => view::new_folder_input_id(request_path),
        PortalField::SaveName => view::save_name_input_id(request_path),
    }
}

pub(crate) fn focus<T: Send + 'static>(
    request_path: &str,
    field: PortalField,
    selection: TextSelection,
) -> Task<T> {
    let id = input_id(request_path, field);
    let select = match selection {
        TextSelection::Keep => Task::none(),
        TextSelection::All => iced::widget::operation::select_all(id.clone()),
        TextSelection::Range { start, end } => {
            iced::widget::operation::select_range(id.clone(), start, end)
        }
    };
    Task::batch([iced::widget::operation::focus(id), select])
}

pub(crate) fn window<T: Send + 'static>(window: window::Id, action: WindowAction) -> Task<T> {
    match action {
        WindowAction::Drag => window::drag(window),
        WindowAction::DragResize(direction) => window::drag_resize(window, direction),
        WindowAction::Minimize => window::minimize(window, true),
        WindowAction::ToggleMaximize => window::toggle_maximize(window),
        WindowAction::GainFocus => window::gain_focus(window),
        WindowAction::Close => window::close(window),
        WindowAction::Resize(size) => window::resize(window, size),
    }
}

/// 走一遍控件树读地址输入框的焦点（编号按请求路径分开，只碰得到这个窗口的框），答给 `reply`。
pub(crate) fn read_address_focus<T: Send + 'static>(
    request_path: &str,
    reply: oneshot::Sender<bool>,
) -> Task<T> {
    let mut reply = Some(reply);
    iced::advanced::widget::operate(AddressInputFocusCheck {
        target: view::address_input_id(request_path),
        is_focused: false,
    })
    .then(move |is_focused: bool| {
        // 只回一次；等的那件活已经被丢掉时没人收。
        if let Some(reply) = reply.take() {
            let _ = reply.send(is_focused);
        }
        Task::none()
    })
}

struct AddressInputFocusCheck {
    target: iced::widget::Id,
    is_focused: bool,
}

impl Operation<bool> for AddressInputFocusCheck {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<bool>)) {
        operate(self);
    }

    fn focusable(
        &mut self,
        id: Option<&iced::widget::Id>,
        _bounds: Rectangle,
        state: &mut dyn Focusable,
    ) {
        if id == Some(&self.target) {
            self.is_focused = state.is_focused();
        }
    }

    fn finish(&self) -> Outcome<bool> {
        Outcome::Some(self.is_focused)
    }
}
