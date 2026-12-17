use smithay_client_toolkit::compositor::SurfaceData;
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keymap, Keysym, Modifiers as XkbModifiers,
};
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, PointerData, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, BTN_LEFT,
    BTN_MIDDLE, BTN_RIGHT,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use tondo::{Axis, InputEvent, Modifiers, PointerButton, ScrollDelta, WindowId};
use wayland_client::protocol::wl_keyboard::WlKeyboard;
use wayland_client::protocol::wl_pointer::{AxisSource, WlPointer};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle};
use xkbcommon::xkb;

use super::window::Client;
use crate::decoration::Zone;
use crate::keys::{key_input, LatinKeys};

impl SeatHandler for Client {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        queue: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        // 输入法跟着键盘走。不放在 new_seat 里：启动时就在的座位不会触发 new_seat，
        // 只会报能力。
        if capability == Capability::Keyboard {
            self.text_input.add_seat(&seat, queue);
            self.transfers.add_seat(&seat, queue);
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let keyboard = self.seats.get_keyboard_with_repeat(
                queue,
                &seat,
                None,
                self.loop_handle.clone(),
                Box::new(|client: &mut Client, _: &WlKeyboard, event: KeyEvent| {
                    client.key_pressed(event);
                }),
            );
            self.keyboard = keyboard.ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let cursor_surface = self.compositor.create_surface(queue);
            let pointer = self.seats.get_pointer_with_theme::<Client, SurfaceData>(
                queue,
                &seat,
                self.shm.wl_shm(),
                cursor_surface,
                ThemeSpec::default(),
            );
            self.pointer = pointer.ok();
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            if let Some(keyboard) = self.keyboard.take() {
                keyboard.release();
            }
        }
        if capability == Capability::Pointer {
            if let Some(pointer) = self.pointer.take() {
                pointer.pointer().release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl KeyboardHandler for Client {
    /// 键盘到了某个窗口或它的弹出面上（菜单抓着输入时在菜单上）：按键交给那个窗口。只有到了窗口本身
    /// 才算它有了焦点。
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        serial: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        let Some((index, popup)) = self.locate(surface) else {
            return;
        };
        let window = self.windows[index].id;
        self.transfers.serial = serial;
        self.keyboard_window = Some(window);
        if popup.is_none() {
            self.windows[index].access.update_window_focus_state(true);
            self.dispatch_input(window, InputEvent::KeyboardFocus(true));
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
    ) {
        let Some((index, popup)) = self.locate(surface) else {
            return;
        };
        let window = self.windows[index].id;
        self.keyboard_window = self.keyboard_window.filter(|id| *id != window);
        if popup.is_none() {
            self.windows[index].access.update_window_focus_state(false);
            // 没有键盘焦点就不知道按着什么，当都松开了；回来时合成器会再报一遍。
            self.set_modifiers(window, Modifiers::default());
            self.dispatch_input(window, InputEvent::KeyboardFocus(false));
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.transfers.serial = serial;
        self.key_pressed(event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: XkbModifiers,
        _: u32,
    ) {
        let Some(window) = self.keyboard_window else {
            return;
        };
        self.set_modifiers(
            window,
            Modifiers {
                ctrl: modifiers.ctrl,
                shift: modifiers.shift,
                alt: modifiers.alt,
                logo: modifiers.logo,
            },
        );
    }

    /// 布局表换了（连上键盘时也来一次）：留下文本，要查拉丁字母时再编（[`WaylandLatinKeys`]）。
    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        keymap: Keymap<'_>,
    ) {
        self.latin_keys = WaylandLatinKeys::Text(keymap.as_string());
    }
}

/// 各键在拉丁字母布局里的字（[`LatinKeys`]）。键盘库手里那份布局表不能跨线程共享、拿不出来，只能照文本另编
/// 一份，要 0.7 ms 上下；多数人一直用拉丁字母布局、从来用不上，所以留着文本，第一次要查时才编，编完文本就丢。
pub(crate) enum WaylandLatinKeys {
    Text(String),
    Table(LatinKeys),
}

impl WaylandLatinKeys {
    fn get(&mut self, code: xkb::Keycode) -> Option<Keysym> {
        if let Self::Text(text) = self {
            let context = xkb::Context::new(
                xkb::CONTEXT_NO_DEFAULT_INCLUDES | xkb::CONTEXT_NO_ENVIRONMENT_NAMES,
            );
            let keymap = xkb::Keymap::new_from_string(
                &context,
                std::mem::take(text),
                xkb::KEYMAP_FORMAT_TEXT_V1,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            );
            *self = Self::Table(
                keymap
                    .map(|keymap| LatinKeys::new(&keymap))
                    .unwrap_or_default(),
            );
        }
        match self {
            Self::Table(table) => table.get(code),
            Self::Text(_) => None,
        }
    }
}

impl Client {
    /// 修饰键在座位上只有一套，经键盘所在的窗口交给应用。
    fn set_modifiers(&mut self, window: WindowId, modifiers: Modifiers) {
        if self.modifiers != modifiers {
            self.modifiers = modifiers;
            self.dispatch_input(window, InputEvent::Modifiers(modifiers));
        }
    }

    pub(crate) fn key_pressed(&mut self, event: KeyEvent) {
        let Some(window) = self.keyboard_window else {
            return;
        };
        let latin_keys = &mut self.latin_keys;
        let input = key_input(event.keysym, event.utf8, self.modifiers, || {
            // 键盘协议给的是 evdev 的键码，键盘库的键码比它大 8。
            latin_keys.get(xkb::Keycode::new(event.raw_code + 8))
        });
        self.dispatch_input(window, InputEvent::Key(input));
    }

    /// 窗口 `index` 的面上的一个指针事件（弹出面上的另算）：外框上的拖着改大小，内容里的交给应用。
    fn window_pointer(&mut self, index: usize, event: &PointerEvent) {
        let window = self.windows[index].id;
        if let PointerEventKind::Leave { .. } = event.kind {
            self.windows[index].frame_edge = None;
            if std::mem::take(&mut self.windows[index].pointer_in_content) {
                self.dispatch_input(window, InputEvent::PointerLeft);
            }
            return;
        }
        let top = &self.windows[index];
        let factor = top.scaling.factor();
        // 在内容里按下以后一直到松开，指针拖到外框上、窗口外也算内容的（拖滑块、选字）。
        let zone = if top.content_grab {
            let margin = f64::from(top.margin);
            Zone::Content {
                x: event.position.0 * factor - margin,
                y: event.position.1 * factor - margin,
            }
        } else {
            top.zone(event.position)
        };
        match zone {
            Zone::Edge(edge) => {
                self.windows[index].frame_edge = Some(edge);
                if std::mem::take(&mut self.windows[index].pointer_in_content) {
                    self.dispatch_input(window, InputEvent::PointerLeft);
                }
                if let PointerEventKind::Press {
                    button: BTN_LEFT, ..
                } = event.kind
                {
                    self.begin_resize(index, edge);
                }
            }
            Zone::Content { x, y } => {
                let top = &mut self.windows[index];
                top.frame_edge = None;
                top.pointer_in_content = true;
                match event.kind {
                    PointerEventKind::Press { .. } => top.content_grab = true,
                    PointerEventKind::Release { .. } => top.content_grab = false,
                    _ => {}
                }
                for input in content_input(&event.kind, x, y, factor)
                    .into_iter()
                    .flatten()
                {
                    self.dispatch_input(window, input);
                }
            }
        }
    }
}

impl PointerHandler for Client {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some((index, popup)) = self.locate(&event.surface) else {
                continue;
            };
            let window = self.windows[index].id;
            if let PointerEventKind::Press { serial, .. } = event.kind {
                if let Some(data) = pointer.data::<PointerData>() {
                    self.last_press = Some((data.seat().clone(), serial));
                }
                self.transfers.serial = serial;
            }
            match event.kind {
                // 指针换了面：之后的坐标按这个面算。新的进入要重新设一次指针形状。
                PointerEventKind::Enter { .. } => {
                    self.pointer_window = Some(window);
                    self.shown_cursor = None;
                    self.dispatch_input(window, InputEvent::PointerSurface(popup));
                }
                PointerEventKind::Leave { .. } => self.pointer_window = None,
                _ => {}
            }
            let Some(_) = popup else {
                self.window_pointer(index, event);
                continue;
            };
            // 弹出面上没有外框，坐标直接是面上的。
            let factor = self.windows[index].scaling.factor();
            let inputs = match event.kind {
                PointerEventKind::Leave { .. } => [Some(InputEvent::PointerLeft), None],
                ref kind => content_input(
                    kind,
                    event.position.0 * factor,
                    event.position.1 * factor,
                    factor,
                ),
            };
            for input in inputs.into_iter().flatten() {
                self.dispatch_input(window, input);
            }
        }
    }
}

/// 内容里的指针事件换成应用的输入（坐标已经是内容的物理像素）。触控板斜着滑时一下有横竖两个。
fn content_input(kind: &PointerEventKind, x: f64, y: f64, factor: f64) -> [Option<InputEvent>; 2] {
    let one = match *kind {
        PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
            InputEvent::PointerMoved { x, y }
        }
        PointerEventKind::Leave { .. } => InputEvent::PointerLeft,
        PointerEventKind::Press { button, .. } => InputEvent::PointerPressed {
            x,
            y,
            button: button_from_code(button),
        },
        PointerEventKind::Release { button, .. } => InputEvent::PointerReleased {
            x,
            y,
            button: button_from_code(button),
        },
        PointerEventKind::Axis {
            horizontal,
            vertical,
            source,
            ..
        } => {
            let scroll = |axis, along| {
                scroll_delta(along, source, factor).map(|delta| InputEvent::Scroll {
                    x,
                    y,
                    axis,
                    delta,
                })
            };
            return [
                scroll(Axis::Vertical, vertical),
                scroll(Axis::Horizontal, horizontal),
            ];
        }
    };
    [Some(one), None]
}

fn scroll_delta(along: AxisScroll, source: Option<AxisSource>, factor: f64) -> Option<ScrollDelta> {
    let continuous = matches!(source, Some(AxisSource::Finger | AxisSource::Continuous));
    if continuous {
        if along.stop {
            return Some(ScrollDelta::Released);
        }
        return (along.absolute != 0.0).then_some(ScrollDelta::Pixels(along.absolute * factor));
    }
    // 滚轮按格算：各合成器一格报的像素数不一样（10、15 都有），格数是一致的。
    (along.discrete != 0).then_some(ScrollDelta::Steps(f64::from(along.discrete)))
}

fn button_from_code(code: u32) -> PointerButton {
    match code {
        BTN_LEFT => PointerButton::Primary,
        BTN_RIGHT => PointerButton::Secondary,
        BTN_MIDDLE => PointerButton::Middle,
        _ => PointerButton::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::WaylandLatinKeys;
    use xkbcommon::xkb::{self, Keycode, Keysym};

    /// 合成器发来的是布局表的文本：第一次查时照它编，查得到别的布局里的拉丁字母。
    #[test]
    fn latin_keys_compile_from_the_compositor_keymap_text_on_first_lookup() {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            "ru,us",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("系统里有 xkeyboard-config");
        let mut latin = WaylandLatinKeys::Text(keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1));
        let key_c = Keycode::new(54);
        assert_eq!(latin.get(key_c), Some(Keysym::c));
        assert!(matches!(latin, WaylandLatinKeys::Table(_)));
        assert_eq!(latin.get(key_c), Some(Keysym::c));
    }
}
