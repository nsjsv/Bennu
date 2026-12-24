//! 键盘（xkbcommon 按服务器上的布局翻，修饰键跟着 XKB 的状态）、指针（滚轮是 4～7 号键）、焦点、指针形状。

use tondo::{Axis, InputEvent, Modifiers, PointerButton, PointerShape, ScrollDelta, WindowId};
use x11rb::connection::Connection as _;
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::xkb::{self, ConnectionExt as _, StateNotifyEvent};
use x11rb::protocol::xproto::{
    ButtonPressEvent, ChangeWindowAttributesAux, ConnectionExt as _, Cursor, EnterNotifyEvent,
    KeyPressEvent, MotionNotifyEvent, NotifyMode, Window as XWindow,
};
use x11rb::resource_manager::Database;
use x11rb::xcb_ffi::XCBConnection;
use xkbcommon::xkb as xkbc;

use super::client::Client;
use crate::cursor::cursor_icon;
use crate::keys::{key_input, LatinKeys};

/// 布局和按着的修饰键：xkbcommon 从服务器读，换了键盘、换了布局重读。
pub(crate) struct Keyboard {
    context: xkbc::Context,
    device: i32,
    state: xkbc::State,
    /// 各键在拉丁字母布局里的字（快捷键用），跟着布局表重建。
    latin: LatinKeys,
}

impl Keyboard {
    pub(crate) fn new(conn: &XCBConnection) -> Result<Self, ReplyOrIdError> {
        let (mut major, mut minor, mut event, mut error) = (0, 0, 0, 0);
        xkbc::x11::setup_xkb_extension(
            conn,
            xkbc::x11::MIN_MAJOR_XKB_VERSION,
            xkbc::x11::MIN_MINOR_XKB_VERSION,
            xkbc::x11::SetupXkbExtensionFlags::NoFlags,
            &mut major,
            &mut minor,
            &mut event,
            &mut error,
        );
        let context = xkbc::Context::new(xkbc::CONTEXT_NO_FLAGS);
        let device = xkbc::x11::get_core_keyboard_device_id(conn);
        let (state, latin) = load_state(&context, conn, device);
        // 换了键盘、布局、按着的修饰键都要知道。
        let events = xkb::EventType::NEW_KEYBOARD_NOTIFY
            | xkb::EventType::MAP_NOTIFY
            | xkb::EventType::STATE_NOTIFY;
        conn.xkb_select_events(
            xkb::ID::USE_CORE_KBD.into(),
            xkb::EventType::from(0u16),
            events,
            xkb::MapPart::from(0u16),
            xkb::MapPart::from(0u16),
            &xkb::SelectEventsAux::new(),
        )?;
        Ok(Self {
            context,
            device,
            state,
            latin,
        })
    }

    fn modifiers(&self) -> Modifiers {
        let active = |name| {
            self.state
                .mod_name_is_active(name, xkbc::STATE_MODS_EFFECTIVE)
        };
        Modifiers {
            ctrl: active(xkbc::MOD_NAME_CTRL),
            shift: active(xkbc::MOD_NAME_SHIFT),
            alt: active(xkbc::MOD_NAME_ALT),
            logo: active(xkbc::MOD_NAME_LOGO),
        }
    }
}

fn load_state(
    context: &xkbc::Context,
    conn: &XCBConnection,
    device: i32,
) -> (xkbc::State, LatinKeys) {
    let keymap =
        xkbc::x11::keymap_new_from_device(context, conn, device, xkbc::KEYMAP_COMPILE_NO_FLAGS);
    let state = xkbc::x11::state_new_from_device(&keymap, conn, device);
    (state, LatinKeys::new(&keymap))
}

/// 主题里的指针，按形状要过的留着（就几种形状）。
pub(crate) struct Cursors {
    handle: x11rb::cursor::Handle,
    loaded: Vec<(PointerShape, Cursor)>,
    /// 做全透明光标（[`PointerShape::Hidden`]）时借来建 1×1 位图的窗口。
    root: x11rb::protocol::xproto::Window,
}

impl Cursors {
    pub(crate) fn new(
        conn: &XCBConnection,
        screen: usize,
        resources: &Database,
    ) -> Result<Self, ReplyOrIdError> {
        Ok(Self {
            handle: x11rb::cursor::Handle::new(conn, screen, resources)?.reply()?,
            loaded: Vec::new(),
            root: conn.setup().roots[screen].root,
        })
    }

    /// 换了主题：找过的都还给服务器。
    pub(crate) fn free(self, conn: &XCBConnection) {
        for (_, cursor) in self.loaded {
            let _ = conn.free_cursor(cursor);
        }
    }

    /// 主题里按现在的名字找，老主题只有老名字。
    fn get(&mut self, conn: &XCBConnection, shape: PointerShape) -> Option<Cursor> {
        if let Some((_, cursor)) = self.loaded.iter().find(|(loaded, _)| *loaded == shape) {
            return Some(*cursor);
        }
        let cursor = match cursor_icon(shape) {
            Some(icon) => {
                let mut names =
                    std::iter::once(icon.name()).chain(icon.alt_names().iter().copied());
                names.find_map(|name| {
                    self.handle
                        .load_cursor(conn, name)
                        .ok()
                        .filter(|id| *id != 0)
                })?
            }
            None => self.blank(conn)?,
        };
        self.loaded.push((shape, cursor));
        Some(cursor)
    }

    /// 全透明的光标：1×1 的位图，掩码全空。建不出来（连接断了、没有 ID 了）时说一声，留着原来的光标。
    fn blank(&self, conn: &XCBConnection) -> Option<Cursor> {
        let made = (|| -> Result<Cursor, ReplyOrIdError> {
            let pixmap = conn.generate_id()?;
            conn.create_pixmap(1, pixmap, self.root, 1, 1)?;
            let cursor = conn.generate_id()?;
            conn.create_cursor(cursor, pixmap, pixmap, 0, 0, 0, 0, 0, 0, 0, 0)?;
            conn.free_pixmap(pixmap)?;
            Ok(cursor)
        })();
        match made {
            Ok(cursor) => Some(cursor),
            Err(error) => {
                eprintln!("建不出藏起来用的空光标：{error}");
                None
            }
        }
    }
}

impl Client {
    pub(crate) fn key_pressed(&mut self, event: KeyPressEvent) {
        self.last_time = event.time;
        let Some((index, _)) = self.locate(event.event) else {
            return;
        };
        let window = self.windows[index].id;
        // 有聚焦的输入框时先给输入法：它没要的再交回来（[`Client::key_down`]）。
        if self.forward_to_ime(window, &event) {
            return;
        }
        self.key_down(window, event.detail);
    }

    pub(crate) fn key_released(&mut self, event: KeyPressEvent) {
        if let Some((index, _)) = self.locate(event.event) {
            let window = self.windows[index].id;
            self.forward_to_ime(window, &event);
        }
    }

    /// 按下一个键（输入法没要的）：按现在的布局翻成键符和字。
    pub(crate) fn key_down(&mut self, window: WindowId, keycode: u8) {
        let code = xkbc::Keycode::from(keycode);
        let keyboard = &self.keyboard;
        let keysym = keyboard.state.key_get_one_sym(code);
        let utf8 = keyboard.state.key_get_utf8(code);
        let input = key_input(keysym, Some(utf8), self.modifiers, || {
            keyboard.latin.get(code)
        });
        self.dispatch_input(window, InputEvent::Key(input));
    }

    /// 按着的修饰键、锁定、布局组变了。
    pub(crate) fn keyboard_state(&mut self, event: StateNotifyEvent) {
        self.keyboard.state.update_mask(
            u32::from(event.base_mods),
            u32::from(event.latched_mods),
            u32::from(event.locked_mods),
            event.base_group as u32,
            event.latched_group as u32,
            u32::from(event.locked_group),
        );
        let modifiers = self.keyboard.modifiers();
        if modifiers == self.modifiers {
            return;
        }
        self.modifiers = modifiers;
        let target = self
            .keyboard_window
            .or_else(|| self.windows.first().map(|top| top.id));
        if let Some(window) = target {
            self.dispatch_input(window, InputEvent::Modifiers(modifiers));
        }
    }

    /// 换了键盘、布局：重读。
    pub(crate) fn keymap_changed(&mut self) {
        let keyboard = &mut self.keyboard;
        keyboard.device = xkbc::x11::get_core_keyboard_device_id(&*self.conn);
        (keyboard.state, keyboard.latin) =
            load_state(&keyboard.context, &self.conn, keyboard.device);
    }

    /// 窗口（不是弹出面）拿到、丢了键盘焦点。抓住键盘、放开引起的不算（开菜单时抓）。
    pub(crate) fn focus_changed(&mut self, xid: XWindow, mode: NotifyMode, focused: bool) {
        if matches!(mode, NotifyMode::GRAB | NotifyMode::UNGRAB) {
            return;
        }
        let Some((index, None)) = self.locate(xid) else {
            return;
        };
        let window = self.windows[index].id;
        self.windows[index]
            .access
            .update_window_focus_state(focused);
        if focused {
            self.keyboard_window = Some(window);
        } else {
            self.keyboard_window = self.keyboard_window.filter(|id| *id != window);
        }
        self.ime_focus(window, focused);
        self.dispatch_input(window, InputEvent::KeyboardFocus(focused));
        self.refresh_window_state(xid);
    }

    /// 指针坐标换成面上的：窗口的换成内容的（落在外框上的是 `None`，见 [`Self::content_point`]），弹出面只建
    /// 了菜单那块时加上它在面上的位置。
    fn surface_point(
        &mut self,
        index: usize,
        popup: Option<u64>,
        x: i16,
        y: i16,
    ) -> Option<(f64, f64)> {
        let Some(popup) = popup else {
            return self.content_point(index, x, y);
        };
        let offset = self.windows[index].popups.origin(popup).unwrap_or((0, 0));
        Some((
            f64::from(i32::from(x) + offset.0),
            f64::from(i32::from(y) + offset.1),
        ))
    }

    pub(crate) fn button(&mut self, event: ButtonPressEvent, pressed: bool) {
        self.last_time = event.time;
        if !pressed && self.drag_released(&event) {
            return;
        }
        if pressed {
            self.last_press = (event.root_x, event.root_y);
        }
        // 菜单开着、抓着指针时在我们的窗口外面按：收起菜单。
        if pressed && self.pressed_outside(&event) {
            return;
        }
        let Some((index, popup)) = self.locate(event.event) else {
            return;
        };
        let window = self.windows[index].id;
        let Some((x, y)) = self.surface_point(index, popup, event.event_x, event.event_y) else {
            // 外框上按左键：拖着改大小。
            if let (true, 1, Some(edge)) = (pressed, event.detail, self.windows[index].frame.edge) {
                self.begin_resize(index, edge);
            }
            return;
        };
        if popup.is_none() && !(4..=7).contains(&event.detail) {
            self.windows[index].frame.content_grab = pressed;
        }
        let input = match event.detail {
            4..=7 if !pressed => return,
            4 | 5 => InputEvent::Scroll {
                x,
                y,
                axis: Axis::Vertical,
                delta: ScrollDelta::Steps(if event.detail == 4 { -1.0 } else { 1.0 }),
            },
            6 | 7 => InputEvent::Scroll {
                x,
                y,
                axis: Axis::Horizontal,
                delta: ScrollDelta::Steps(if event.detail == 6 { -1.0 } else { 1.0 }),
            },
            button => {
                let button = match button {
                    1 => PointerButton::Primary,
                    2 => PointerButton::Middle,
                    3 => PointerButton::Secondary,
                    8 => PointerButton::Back,
                    9 => PointerButton::Forward,
                    _ => PointerButton::Other,
                };
                match pressed {
                    true => InputEvent::PointerPressed { x, y, button },
                    false => InputEvent::PointerReleased { x, y, button },
                }
            }
        };
        self.dispatch_input(window, input);
    }

    pub(crate) fn pointer_moved(&mut self, event: MotionNotifyEvent) {
        if self.drag_moved(&event) {
            return;
        }
        let Some((index, popup)) = self.locate(event.event) else {
            return;
        };
        let window = self.windows[index].id;
        if let Some((x, y)) = self.surface_point(index, popup, event.event_x, event.event_y) {
            self.dispatch_input(window, InputEvent::PointerMoved { x, y });
        }
    }

    /// 指针进了窗口或弹出面：之后的坐标按这个面算。抓住指针、放开引起的不算。
    pub(crate) fn pointer_entered(&mut self, event: EnterNotifyEvent) {
        if event.mode != NotifyMode::NORMAL {
            return;
        }
        let Some((index, popup)) = self.locate(event.event) else {
            return;
        };
        let window = self.windows[index].id;
        self.pointer_window = Some(window);
        self.windows[index].shown_cursor = None;
        self.dispatch_input(window, InputEvent::PointerSurface(popup));
        if let Some((x, y)) = self.surface_point(index, popup, event.event_x, event.event_y) {
            self.dispatch_input(window, InputEvent::PointerMoved { x, y });
        }
    }

    pub(crate) fn pointer_left(&mut self, event: EnterNotifyEvent) {
        if event.mode != NotifyMode::NORMAL {
            return;
        }
        let Some((index, _)) = self.locate(event.event) else {
            return;
        };
        let top = &mut self.windows[index];
        let window = top.id;
        top.frame.edge = None;
        top.frame.pointer_in_content = false;
        self.pointer_window = None;
        self.dispatch_input(window, InputEvent::PointerLeft);
    }

    /// 指针所在窗口要的形状（弹出面上也是那个窗口的）；在外框上时是改大小的箭头。
    pub(crate) fn refresh_pointer_shape(&mut self) {
        let Some(index) = self.pointer_window.and_then(|window| self.index_of(window)) else {
            return;
        };
        let top = &self.windows[index];
        let shape = match top.frame.edge {
            Some(edge) => edge.pointer_shape(),
            None => self.app.pointer_shape(top.id),
        };
        if self.windows[index].shown_cursor == Some(shape) {
            return;
        }
        let Some(cursor) = self.cursors.get(&self.conn, shape) else {
            return;
        };
        let top = &mut self.windows[index];
        top.shown_cursor = Some(shape);
        let aux = ChangeWindowAttributesAux::new().cursor(cursor);
        let _ = self.conn.change_window_attributes(top.xid, &aux);
        for xid in top.popups.windows() {
            let _ = self.conn.change_window_attributes(xid, &aux);
        }
    }
}
