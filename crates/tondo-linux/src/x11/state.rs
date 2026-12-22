//! 窗口管理器给的窗口状态（`_NET_WM_STATE`、`_NET_WM_ALLOWED_ACTIONS`、有没有焦点），和要它做的事（拖、
//! 最大化、最小化、全屏、窗口菜单）。都是 EWMH 里的约定，映射以后的改动发给根窗口。

use std::sync::atomic::{AtomicU64, Ordering};

use tondo::{InputEvent, WindowAction, WindowState};
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask,
    PropMode, Window as XWindow,
};
use x11rb::wrapper::ConnectionExt as _;

use super::client::Client;
use crate::decoration::Edge;
use crate::inhibit::BusInhibit;

/// `_NET_WM_MOVERESIZE` 里「挪」那个方向。
const MOVE: u32 = 8;
/// `_NET_WM_STATE` 消息里的加上、去掉。
const ADD: u32 = 1;
const REMOVE: u32 = 0;
/// 消息是普通程序发的（不是任务栏这些）。
const FROM_APPLICATION: u32 = 1;
/// `WM_CHANGE_STATE` 里的最小化（ICCCM 的 IconicState）。
const ICONIC: u32 = 3;

impl Client {
    /// 窗口管理器改了窗口 `xid` 的状态属性、窗口映射了、焦点变了：重新读，变了告诉应用。
    pub(crate) fn refresh_window_state(&mut self, xid: XWindow) {
        let Some((index, None)) = self.locate(xid) else {
            return;
        };
        let states = self
            .atom_list(xid, self.atoms._NET_WM_STATE)
            .unwrap_or_default();
        // 不设 `_NET_WM_ALLOWED_ACTIONS` 的窗口管理器：当什么都能做。
        let allowed = self.atom_list(xid, self.atoms._NET_WM_ALLOWED_ACTIONS);
        let atoms = &self.atoms;
        let has = |atom: Atom| states.contains(&atom);
        let can = |atom: Atom| allowed.as_ref().is_none_or(|list| list.contains(&atom));
        let window = self.windows[index].id;
        let state = WindowState {
            maximized: has(atoms._NET_WM_STATE_MAXIMIZED_VERT)
                && has(atoms._NET_WM_STATE_MAXIMIZED_HORZ),
            fullscreen: has(atoms._NET_WM_STATE_FULLSCREEN),
            tiled: false,
            active: self.keyboard_window == Some(window),
            can_maximize: can(atoms._NET_WM_ACTION_MAXIMIZE_VERT)
                && can(atoms._NET_WM_ACTION_MAXIMIZE_HORZ),
            can_minimize: can(atoms._NET_WM_ACTION_MINIMIZE),
            can_fullscreen: can(atoms._NET_WM_ACTION_FULLSCREEN),
            has_menu: self.wm_shows_menu,
            can_blur: self.can_blur,
        };
        if self.windows[index].state.replace(state) != Some(state) {
            // 最大化、全屏时贴满，不画外框；没在用时阴影淡一些。
            let bare = state.maximized || state.fullscreen;
            self.windows[index]
                .frame
                .decoration
                .configure(bare, state.active);
            if let Err(error) = self.fit_content(index) {
                self.fail(error.into());
            }
            self.dispatch_input(window, InputEvent::WindowState(state));
        }
    }

    /// 窗口上一个原子列表属性；没设是 `None`。
    pub(crate) fn atom_list(&self, xid: XWindow, property: Atom) -> Option<Vec<Atom>> {
        let reply = self
            .conn
            .get_property(false, xid, property, AtomEnum::ATOM, 0, 64)
            .ok()?
            .reply()
            .ok()?;
        (reply.type_ != x11rb::NONE).then(|| reply.value32().into_iter().flatten().collect())
    }

    /// 窗口映射以后加上、去掉 `_NET_WM_STATE` 里的一项（全屏、模态；映射前直接设属性，见
    /// [`Self::create_window`]）。
    pub(crate) fn change_wm_state(&self, index: usize, state: Atom, wanted: bool) {
        let change = if wanted { ADD } else { REMOVE };
        let message = [change, state, 0, FROM_APPLICATION, 0];
        self.send_to_window_manager(index, self.atoms._NET_WM_STATE, message);
    }

    /// 请窗口管理器把窗口 `index` 提到前面、给它焦点，时刻是 `time`（用户要的那一刻）。
    pub(crate) fn request_activation(&self, index: usize, time: u32) {
        let message = [FROM_APPLICATION, time, 0, 0, 0];
        self.send_to_window_manager(index, self.atoms._NET_ACTIVE_WINDOW, message);
    }

    /// 应用要窗口管理器对窗口 `index` 做的。拖、窗口菜单从最近一次按下的地方开始，先放开按下时的
    /// 隐式抓取：抓着的话窗口管理器抓不到指针。
    pub(crate) fn window_action(&mut self, index: usize, action: WindowAction) {
        let atoms = &self.atoms;
        let (x, y) = self.last_press;
        let (x, y) = (x as u32, y as u32);
        let (kind, message) = match action {
            WindowAction::Move => (atoms._NET_WM_MOVERESIZE, [x, y, MOVE, 1, FROM_APPLICATION]),
            WindowAction::Maximize | WindowAction::Unmaximize => {
                let change = match action {
                    WindowAction::Maximize => ADD,
                    _ => REMOVE,
                };
                let (vertical, horizontal) = (
                    atoms._NET_WM_STATE_MAXIMIZED_VERT,
                    atoms._NET_WM_STATE_MAXIMIZED_HORZ,
                );
                (
                    atoms._NET_WM_STATE,
                    [change, vertical, horizontal, FROM_APPLICATION, 0],
                )
            }
            WindowAction::Minimize => (atoms.WM_CHANGE_STATE, [ICONIC, 0, 0, 0, 0]),
            // 第一个是输入设备的编号，0 让窗口管理器用核心指针。
            WindowAction::ShowMenu { .. } => (atoms._GTK_SHOW_WINDOW_MENU, [0, x, y, 0, 0]),
        };
        if matches!(action, WindowAction::Move | WindowAction::ShowMenu { .. }) {
            let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        }
        self.send_to_window_manager(index, kind, message);
    }

    /// 按住外框的一条边：交给窗口管理器拖着改大小，从最近一次按下的地方开始。先放开按下时的隐式抓取。
    pub(crate) fn begin_resize(&self, index: usize, edge: Edge) {
        // `_NET_WM_MOVERESIZE` 的方向：从左上角起顺时针。
        let direction = match edge {
            Edge::TopLeft => 0,
            Edge::Top => 1,
            Edge::TopRight => 2,
            Edge::Right => 3,
            Edge::BottomRight => 4,
            Edge::Bottom => 5,
            Edge::BottomLeft => 6,
            Edge::Left => 7,
        };
        let (x, y) = self.last_press;
        let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        let message = [x as u32, y as u32, direction, 1, FROM_APPLICATION];
        self.send_to_window_manager(index, self.atoms._NET_WM_MOVERESIZE, message);
    }

    fn send_to_window_manager(&self, index: usize, kind: Atom, message: [u32; 5]) {
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ClientMessageEvent::new(32, self.windows[index].xid, kind, message),
        );
    }
}

impl Client {
    /// 窗口 `index` 照应用说的拿着、撤销「别黑屏」（[`tondo::Window::keep_awake`]，经 D-Bus）。
    pub(crate) fn sync_keep_awake(&mut self, index: usize) {
        let top = &self.windows[index];
        let awake = match (top.spec.keep_awake.as_deref(), top.awake.is_some()) {
            (Some(reason), false) => BusInhibit::start(&self.bus, &self.app_id, reason),
            (None, true) => None,
            _ => return,
        };
        self.windows[index].awake = awake;
    }
}

/// 程序自己启动时的启动通知编号（启动器、任务栏给的）。只用一次。
pub(crate) fn startup_id() -> Option<String> {
    std::env::var("DESKTOP_STARTUP_ID")
        .ok()
        .filter(|id| !id.is_empty())
}

/// 启动通知编号末尾的 `_TIME<时刻>`：用户点下启动的那一刻，窗口管理器拿它判断是不是抢焦点。
fn startup_time(id: &str) -> Option<u32> {
    id.rsplit_once("_TIME")?.1.parse().ok()
}

/// 给要开的别的程序编一个启动通知编号（[`tondo::Application::launches`] 的令牌）：程序名、进程号、第几个，
/// 末尾是最近一次输入的时刻。新程序把这个时刻当成自己窗口的用户时刻，窗口管理器凭它判断不是抢焦点。还没
/// 输入过（时刻是 0）不带时刻：用户时刻 0 的意思是「别给焦点」。
fn launch_id(app_id: &str, time: u32) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = format!(
        "{app_id}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    match time {
        x11rb::CURRENT_TIME => id,
        time => format!("{id}_TIME{time}"),
    }
}

/// 启动通知消息里的值：有空格、引号、反斜杠的加引号转义。
fn quoted(value: &str) -> String {
    if !value.contains([' ', '"', '\\']) {
        return value.to_owned();
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

impl Client {
    /// 窗口映射以前记下它是哪一次启动的（`_NET_STARTUP_ID`）：窗口管理器按它给焦点。
    pub(crate) fn set_startup_id(&self, xid: XWindow, id: &str) -> Result<(), ReplyOrIdError> {
        self.conn.change_property8(
            PropMode::REPLACE,
            xid,
            self.atoms._NET_STARTUP_ID,
            self.atoms.UTF8_STRING,
            id.as_bytes(),
        )?;
        Ok(())
    }

    /// 告诉显示启动反馈的（任务栏、转圈的光标）这一次启动完了：按启动通知的约定，消息拆成 20 字节一段
    /// 发给根窗口。
    pub(crate) fn finish_startup(&self, xid: XWindow, id: &str) {
        let message = format!("remove: ID={}\0", quoted(id));
        for (index, chunk) in message.as_bytes().chunks(20).enumerate() {
            let mut data = [0u8; 20];
            data[..chunk.len()].copy_from_slice(chunk);
            let kind = match index {
                0 => self.atoms._NET_STARTUP_INFO_BEGIN,
                _ => self.atoms._NET_STARTUP_INFO,
            };
            let _ = self.conn.send_event(
                false,
                self.root,
                EventMask::PROPERTY_CHANGE,
                ClientMessageEvent::new(8, xid, kind, data),
            );
        }
    }

    /// 应用新报的要开的程序：X11 上令牌就是自己编的启动通知编号，下一轮交给应用（不在处理完一件事的半路
    /// 再改应用状态）。不发启动通知的「new」消息：那要写新程序的名字，应用没给；焦点只靠编号里的时刻。
    pub(crate) fn sync_launches(&mut self) {
        for id in self.launches.fresh(self.app.launches()) {
            let token = launch_id(&self.app_id, self.last_time);
            self.loop_handle.insert_idle(move |client| {
                if client.launches.answer(id) {
                    client.app.launch_token(id, Some(token));
                    client.after_event();
                }
            });
        }
    }

    /// 窗口 `index` 要的这一次「改成这么大」（[`tondo::Window::resize`]）还没做的话请窗口管理器改：外框那一圈
    /// 加在外面，改好了照常从 `ConfigureNotify` 知道。最大化、全屏时窗口管理器定大小，只记下做过了。
    pub(crate) fn sync_resize(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let top = &mut self.windows[index];
        let wanted = top.spec.resize.clone();
        if wanted.is_none() || top.resized_to == wanted {
            return Ok(());
        }
        top.resized_to = wanted.clone();
        let floating = top
            .state
            .is_none_or(|state| !(state.maximized || state.fullscreen));
        let Some(resize) = wanted.filter(|_| floating) else {
            return Ok(());
        };
        let (width, height) = resize.size();
        let (min_width, min_height) = top.spec.min_size;
        let (xid, margin) = (top.xid, top.frame.margin as u32);
        let (width, height) = self.physical((width.max(min_width), height.max(min_height)));
        self.conn.configure_window(
            xid,
            &ConfigureWindowAux::new()
                .width(width + 2 * margin)
                .height(height + 2 * margin),
        )?;
        Ok(())
    }

    /// 窗口 `index` 要的这一次「提到前面」（[`tondo::Window::activation`]）还没做的话做掉：带着启动通知编号
    /// 的先按启动通知收尾，再请窗口管理器激活，时刻用编号里的（没有就用最近一次输入的）。
    pub(crate) fn sync_activation(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let top = &mut self.windows[index];
        let wanted = top.spec.activation.clone();
        if wanted.is_none() || top.activated == wanted {
            return Ok(());
        }
        top.activated = wanted.clone();
        let xid = top.xid;
        let id = wanted.as_ref().and_then(|activation| activation.token());
        if let Some(id) = id {
            self.set_startup_id(xid, id)?;
            self.finish_startup(xid, id);
        }
        let time = id.and_then(startup_time).unwrap_or(self.last_time);
        self.request_activation(index, time);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{launch_id, quoted, startup_time};

    #[test]
    fn startup_ids_give_their_time_and_are_quoted_when_needed() {
        assert_eq!(
            startup_time("launcher-1234-host-demo_TIME87654321"),
            Some(87654321)
        );
        assert_eq!(startup_time("no-time-here"), None);
        assert_eq!(quoted("plain_TIME1"), "plain_TIME1");
        let launched = launch_id("io.example.App", 4242);
        assert_eq!(startup_time(&launched), Some(4242));
        assert_ne!(launched, launch_id("io.example.App", 4242), "每次都是新的");
        assert_eq!(startup_time(&launch_id("io.example.App", 0)), None);
        assert_eq!(quoted(r#"a b"c\d"#), r#""a b\"c\\d""#);
    }
}
