use tondo::{ImeInput, InputEvent, Preedit, Rect};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    self, ContentHint, ContentPurpose, ZwpTextInputV3,
};

use crate::window::WindowState;

/// 和输入法打交道（text-input-v3）：应用有聚焦的输入框时打开输入法、告诉它光标在哪，
/// 把它发来的拼写、上屏、删字按批交给应用。
#[derive(Default)]
pub(crate) struct TextInput {
    manager: Option<ZwpTextInputManagerV3>,
    object: Option<ZwpTextInputV3>,
    /// 合成器说键盘焦点在我们的窗口上，可以打开输入法。
    entered: bool,
    /// 已经打开时上一次告诉输入法的光标位置（逻辑像素）。
    enabled_at: Option<Rect>,
    pending: PendingIme,
}

/// 协议是双缓冲的：一批更新到 `done` 才生效，这一批没提到的拼写就是清掉。
#[derive(Default)]
struct PendingIme {
    preedit: Option<Preedit>,
    commit: Option<String>,
    delete: Option<(u32, u32)>,
}

impl TextInput {
    pub(crate) fn bind(globals: &GlobalList, queue: &QueueHandle<WindowState>) -> Self {
        Self {
            manager: globals.bind(queue, 1..=1, ()).ok(),
            ..Self::default()
        }
    }

    pub(crate) fn add_seat(&mut self, seat: &WlSeat, queue: &QueueHandle<WindowState>) {
        if let (Some(manager), None) = (&self.manager, &self.object) {
            self.object = Some(manager.get_text_input(seat, queue, ()));
        }
    }

    /// 按应用当前的光标位置（逻辑像素，`None` = 没有聚焦的输入框）开关输入法、挪候选框。
    pub(crate) fn sync(&mut self, cursor: Option<Rect>) {
        let Some(object) = &self.object else {
            return;
        };
        if !self.entered {
            return;
        }
        match (cursor, self.enabled_at) {
            (Some(rect), None) => {
                object.enable();
                object.set_content_type(ContentHint::None, ContentPurpose::Normal);
                object.set_cursor_rectangle(rect.x, rect.y, rect.width, rect.height);
                object.commit();
                self.enabled_at = Some(rect);
            }
            (Some(rect), Some(previous)) if rect != previous => {
                object.set_cursor_rectangle(rect.x, rect.y, rect.width, rect.height);
                object.commit();
                self.enabled_at = Some(rect);
            }
            (None, Some(_)) => {
                object.disable();
                object.commit();
                self.enabled_at = None;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for WindowState {
    fn event(
        state: &mut Self,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event;
        match event {
            Event::Enter { surface } if &surface == state.surface() => {
                state.text_input.entered = true;
                state.text_input.enabled_at = None;
                state.sync_text_input();
            }
            Event::Leave { .. } => {
                state.text_input.entered = false;
                state.text_input.enabled_at = None;
                state.text_input.pending = PendingIme::default();
                state.dispatch_input(InputEvent::Ime(ImeInput::Preedit(None)));
                state.after_input();
            }
            Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                state.text_input.pending.preedit = text.map(|text| Preedit {
                    text,
                    cursor: (cursor_begin >= 0 && cursor_end >= 0)
                        .then_some((cursor_begin as usize, cursor_end as usize)),
                });
            }
            Event::CommitString { text } => state.text_input.pending.commit = text,
            Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => state.text_input.pending.delete = Some((before_length, after_length)),
            Event::Done { .. } => {
                let pending = std::mem::take(&mut state.text_input.pending);
                if let Some((before, after)) = pending.delete {
                    state.dispatch_input(InputEvent::Ime(ImeInput::DeleteSurrounding {
                        before: before as usize,
                        after: after as usize,
                    }));
                }
                if let Some(text) = pending.commit {
                    state.dispatch_input(InputEvent::Ime(ImeInput::Commit(text)));
                }
                state.dispatch_input(InputEvent::Ime(ImeInput::Preedit(pending.preedit)));
                state.after_input();
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(WindowState: ignore ZwpTextInputManagerV3);
