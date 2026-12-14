use smithay_client_toolkit::compositor::SurfaceData;
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers as XkbModifiers,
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

use super::window::Client;
use crate::decoration::Zone;
use crate::keys::key_input;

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
        self.after_event();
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
        self.after_event();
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
        self.after_event();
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
        self.dispatch_input(
            window,
            InputEvent::Key(key_input(event.keysym, event.utf8, self.modifiers)),
        );
        self.after_event();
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
        self.after_event();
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
