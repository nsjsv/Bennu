//! 输入法（XIM，fcitx5、ibus 都支持，`XMODIFIERS=@im=…` 指定）：每个窗口一个输入上下文；拼写由我们自己
//! 画（输入法给拼写的回调，像 Wayland 的 text-input 那样交给应用），候选框贴着光标。有聚焦的输入框时按键
//! 先给输入法，它没要的交回来照常处理。没有输入法在跑时什么都不做。

use std::collections::VecDeque;
use std::rc::Rc;

use tondo::{ImeInput, InputEvent, Preedit, WindowId};
use x11rb::protocol::xproto::{KeyPressEvent, Window as XWindow, KEY_PRESS_EVENT};
use x11rb::protocol::Event;
use x11rb::xcb_ffi::XCBConnection;
use xim::x11rb::X11rbClient;
use xim::{
    AttributeName, Client as _, ClientError, ClientHandler, Feedback, ForwardEventFlag, InputStyle,
    Point, PreeditDrawStatus,
};

use super::client::Client;

type Xim = X11rbClient<Rc<XCBConnection>>;

pub(crate) struct Ime {
    client: Option<Xim>,
    state: ImeState,
}

#[derive(Default)]
struct ImeState {
    /// 输入法打开以后的编号。
    method: Option<u16>,
    /// 输入法还没打开时建的窗口，打开了再建上下文。
    waiting: Vec<(WindowId, XWindow)>,
    /// 等着输入法回上下文编号的窗口，按请求的先后。
    creating: VecDeque<(WindowId, XWindow)>,
    contexts: Vec<Context>,
    /// 输入法交来的，处理完一个 X 事件以后交给应用。
    events: Vec<(WindowId, ImeEvent)>,
}

struct Context {
    window: WindowId,
    id: u16,
    /// 现在的拼写（按字算位置，输入法按字改）。
    preedit: Vec<char>,
    /// 上次告诉输入法的光标位置（窗口里的物理像素）。
    spot: Option<(i16, i16)>,
}

enum ImeEvent {
    Commit(String),
    Preedit(Option<Preedit>),
    /// 输入法没要的按键：照常处理。
    Key(u8),
}

impl Ime {
    pub(crate) fn new(conn: &Rc<XCBConnection>, screen: usize) -> Self {
        Self {
            client: X11rbClient::init(Rc::clone(conn), screen, None).ok(),
            state: ImeState::default(),
        }
    }

    /// 新窗口：输入法开着就建它的上下文，没开着等开了再建。
    pub(crate) fn create_context(&mut self, window: WindowId, xid: XWindow) {
        match (&mut self.client, self.state.method) {
            (Some(client), Some(method)) => {
                if create_ic(client, method, xid).is_ok() {
                    self.state.creating.push_back((window, xid));
                }
            }
            _ => self.state.waiting.push((window, xid)),
        }
    }

    /// 窗口收掉了：它的上下文也不要了。
    pub(crate) fn forget(&mut self, window: WindowId) {
        let state = &mut self.state;
        state.waiting.retain(|(id, _)| *id != window);
        state.creating.retain(|(id, _)| *id != window);
        let Some(position) = state
            .contexts
            .iter()
            .position(|context| context.window == window)
        else {
            return;
        };
        let context = state.contexts.remove(position);
        if let (Some(client), Some(method)) = (&mut self.client, state.method) {
            let _ = client.destroy_ic(method, context.id);
        }
    }

    fn context(&self, window: WindowId) -> Option<(u16, u16)> {
        let method = self.state.method?;
        let context = self
            .state
            .contexts
            .iter()
            .find(|context| context.window == window)?;
        Some((method, context.id))
    }
}

fn create_ic(client: &mut Xim, method: u16, xid: XWindow) -> Result<(), ClientError> {
    let attributes = client
        .build_ic_attributes()
        .push(
            AttributeName::InputStyle,
            InputStyle::PREEDIT_CALLBACKS | InputStyle::STATUS_NOTHING,
        )
        .push(AttributeName::ClientWindow, xid)
        .push(AttributeName::FocusWindow, xid)
        .build();
    client.create_ic(method, attributes)
}

/// 输入法用哪种语言环境：跟着系统的，去掉编码；没设按英文。
fn locale() -> String {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .map(|value| value.split('.').next().unwrap_or_default().to_owned())
        .filter(|value| value != "C" && value != "POSIX")
        .unwrap_or_else(|| "en_US".to_owned())
}

impl ImeState {
    fn window_of(&self, id: u16) -> Option<WindowId> {
        self.contexts
            .iter()
            .find(|context| context.id == id)
            .map(|context| context.window)
    }
}

impl ClientHandler<Xim> for ImeState {
    fn handle_connect(&mut self, client: &mut Xim) -> Result<(), ClientError> {
        client.open(&locale())
    }

    fn handle_open(&mut self, client: &mut Xim, method: u16) -> Result<(), ClientError> {
        self.method = Some(method);
        for (window, xid) in std::mem::take(&mut self.waiting) {
            create_ic(client, method, xid)?;
            self.creating.push_back((window, xid));
        }
        Ok(())
    }

    fn handle_create_ic(&mut self, _: &mut Xim, _: u16, id: u16) -> Result<(), ClientError> {
        if let Some((window, _)) = self.creating.pop_front() {
            self.contexts.push(Context {
                window,
                id,
                preedit: Vec::new(),
                spot: None,
            });
        }
        Ok(())
    }

    fn handle_commit(
        &mut self,
        _: &mut Xim,
        _: u16,
        id: u16,
        text: &str,
    ) -> Result<(), ClientError> {
        if let Some(window) = self.window_of(id) {
            self.events
                .push((window, ImeEvent::Commit(text.to_owned())));
        }
        Ok(())
    }

    fn handle_forward_event(
        &mut self,
        _: &mut Xim,
        _: u16,
        id: u16,
        _: ForwardEventFlag,
        event: KeyPressEvent,
    ) -> Result<(), ClientError> {
        if let (Some(window), KEY_PRESS_EVENT) = (self.window_of(id), event.response_type & 0x7f) {
            self.events.push((window, ImeEvent::Key(event.detail)));
        }
        Ok(())
    }

    fn handle_preedit_draw(
        &mut self,
        _: &mut Xim,
        _: u16,
        id: u16,
        caret: i32,
        changed_first: i32,
        changed_length: i32,
        status: PreeditDrawStatus,
        text: &str,
        _: Vec<Feedback>,
    ) -> Result<(), ClientError> {
        let Some(context) = self.contexts.iter_mut().find(|context| context.id == id) else {
            return Ok(());
        };
        let preedit = &mut context.preedit;
        let start = (changed_first.max(0) as usize).min(preedit.len());
        let end = (start + changed_length.max(0) as usize).min(preedit.len());
        let inserted = match status.contains(PreeditDrawStatus::NO_STRING) {
            true => Vec::new(),
            false => text.chars().collect(),
        };
        preedit.splice(start..end, inserted);
        let shown = (!preedit.is_empty()).then(|| {
            let text: String = preedit.iter().collect();
            let caret: usize = preedit
                .iter()
                .take(caret.max(0) as usize)
                .map(|letter| letter.len_utf8())
                .sum();
            Preedit {
                text,
                cursor: Some((caret, caret)),
            }
        });
        let window = context.window;
        self.events.push((window, ImeEvent::Preedit(shown)));
        Ok(())
    }

    fn handle_preedit_done(&mut self, _: &mut Xim, _: u16, id: u16) -> Result<(), ClientError> {
        if let Some(context) = self.contexts.iter_mut().find(|context| context.id == id) {
            context.preedit.clear();
            let window = context.window;
            self.events.push((window, ImeEvent::Preedit(None)));
        }
        Ok(())
    }

    fn handle_disconnect(&mut self) {
        self.method = None;
        self.contexts.clear();
        self.creating.clear();
    }
}

impl Client {
    /// 输入法的协议走 X 事件：是它的就交给它，它交来的转给应用。返回事件是不是它的。
    pub(crate) fn filter_ime(&mut self, event: &Event) -> bool {
        let Some(client) = &mut self.ime.client else {
            return false;
        };
        let consumed = match client.filter_event(event, &mut self.ime.state) {
            Ok(consumed) => consumed,
            // 输入法退出了、协议出错：当没有输入法。
            Err(_) => {
                self.ime.client = None;
                self.ime.state = ImeState::default();
                false
            }
        };
        for (window, event) in std::mem::take(&mut self.ime.state.events) {
            match event {
                ImeEvent::Commit(text) => {
                    self.dispatch_input(window, InputEvent::Ime(ImeInput::Commit(text)));
                }
                ImeEvent::Preedit(preedit) => {
                    self.dispatch_input(window, InputEvent::Ime(ImeInput::Preedit(preedit)));
                }
                ImeEvent::Key(keycode) => self.key_down(window, keycode),
            }
        }
        consumed
    }

    /// 窗口里有聚焦的输入框：按键（按下、松开）先给输入法。返回给了没有。
    pub(crate) fn forward_to_ime(&mut self, window: WindowId, event: &KeyPressEvent) -> bool {
        if self.app.text_cursor(window).is_none() {
            return false;
        }
        let (Some((method, id)), Some(client)) = (self.ime.context(window), &mut self.ime.client)
        else {
            return false;
        };
        client
            .forward_event(method, id, ForwardEventFlag::empty(), event)
            .is_ok()
    }

    /// 窗口拿到、丢了键盘焦点：告诉输入法。
    pub(crate) fn ime_focus(&mut self, window: WindowId, focused: bool) {
        let (Some((method, id)), Some(client)) = (self.ime.context(window), &mut self.ime.client)
        else {
            return;
        };
        let _ = match focused {
            true => client.set_focus(method, id),
            false => client.unset_focus(method, id),
        };
    }

    /// 候选框贴着有键盘焦点的窗口里输入框的光标（下边）。
    pub(crate) fn sync_text_input(&mut self) {
        let Some(window) = self.keyboard_window else {
            return;
        };
        let Some(rect) = self.app.text_cursor(window) else {
            return;
        };
        // 光标按内容算，候选框按 X 窗口算：加上外框。
        let margin = self
            .index_of(window)
            .map_or(0, |index| self.windows[index].frame.margin);
        let spot = ((rect.x + margin) as i16, (rect.bottom() + margin) as i16);
        let (Some((method, id)), Some(client)) = (self.ime.context(window), &mut self.ime.client)
        else {
            return;
        };
        let Some(context) = self
            .ime
            .state
            .contexts
            .iter_mut()
            .find(|context| context.id == id)
        else {
            return;
        };
        if context.spot == Some(spot) {
            return;
        }
        context.spot = Some(spot);
        let attributes = client
            .build_ic_attributes()
            .nested_list(AttributeName::PreeditAttributes, |list| {
                list.push(
                    AttributeName::SpotLocation,
                    Point {
                        x: spot.0,
                        y: spot.1,
                    },
                );
            })
            .build();
        let _ = client.set_ic_values(method, id, attributes);
    }
}
