use smithay_client_toolkit::compositor::SurfaceData;
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers as XkbModifiers,
};
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, PointerData, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, BTN_LEFT,
    BTN_MIDDLE, BTN_RIGHT,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use tondo::{Axis, InputEvent, Key, KeyInput, Modifiers, PointerButton, ScrollDelta};
use wayland_client::protocol::wl_keyboard::WlKeyboard;
use wayland_client::protocol::wl_pointer::{AxisSource, WlPointer};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle};

use crate::decoration::Zone;
use crate::window::WindowState;

impl SeatHandler for WindowState {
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
                Box::new(|state: &mut WindowState, _: &WlKeyboard, event: KeyEvent| {
                    state.key_pressed(event);
                }),
            );
            self.keyboard = keyboard.ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let cursor_surface = self.compositor.create_surface(queue);
            let pointer = self
                .seats
                .get_pointer_with_theme::<WindowState, SurfaceData>(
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

impl KeyboardHandler for WindowState {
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
        if surface == self.surface() {
            self.transfers.serial = serial;
            self.dispatch_input(InputEvent::KeyboardFocus(true));
            self.after_input();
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
        if surface == self.surface() {
            // 没有键盘焦点就不知道按着什么，当都松开了；回来时合成器会再报一遍。
            self.set_modifiers(Modifiers::default());
            self.dispatch_input(InputEvent::KeyboardFocus(false));
            self.after_input();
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
        self.set_modifiers(Modifiers {
            ctrl: modifiers.ctrl,
            shift: modifiers.shift,
            alt: modifiers.alt,
            logo: modifiers.logo,
        });
        self.after_input();
    }
}

impl WindowState {
    fn set_modifiers(&mut self, modifiers: Modifiers) {
        if self.modifiers != modifiers {
            self.modifiers = modifiers;
            self.dispatch_input(InputEvent::Modifiers(modifiers));
        }
    }

    pub(crate) fn key_pressed(&mut self, event: KeyEvent) {
        // 按着 Ctrl 时键盘库把字母换成控制字符（Ctrl+C 是 0x03）：快捷键要的是那个字母，
        // 从键符取回来。
        let text = event
            .utf8
            .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
            .or_else(|| {
                event
                    .keysym
                    .key_char()
                    .filter(|letter| !letter.is_control())
                    .map(String::from)
            });
        self.dispatch_input(InputEvent::Key(KeyInput {
            key: key_from_keysym(event.keysym),
            text,
            modifiers: self.modifiers,
        }));
        self.after_input();
    }
}

impl PointerHandler for WindowState {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        let factor = self.scaling.factor();
        for event in events {
            let popup = self.popups.id_of(&event.surface);
            if popup.is_none() && &event.surface != self.surface() {
                continue;
            }
            if let PointerEventKind::Press { serial, .. } = event.kind {
                if let Some(data) = pointer.data::<PointerData>() {
                    self.last_press = Some((data.seat().clone(), serial));
                }
                self.transfers.serial = serial;
            }
            if let PointerEventKind::Enter { .. } = event.kind {
                // 指针换了面：之后的坐标按这个面算。新的进入要重新设一次指针形状。
                self.shown_cursor = None;
                self.dispatch_input(InputEvent::PointerSurface(popup));
            }
            // 弹出面上没有外框，坐标直接是面上的。
            if popup.is_some() {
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
                    self.dispatch_input(input);
                }
                continue;
            }
            if let PointerEventKind::Leave { .. } = event.kind {
                self.frame_edge = None;
                if std::mem::take(&mut self.pointer_in_content) {
                    self.dispatch_input(InputEvent::PointerLeft);
                }
                continue;
            }
            // 在内容里按下以后一直到松开，指针拖到外框上、窗口外也算内容的（拖滑块、选字）。
            let zone = if self.content_grab {
                let margin = f64::from(self.margin);
                Zone::Content {
                    x: event.position.0 * factor - margin,
                    y: event.position.1 * factor - margin,
                }
            } else {
                self.zone(event.position)
            };
            match zone {
                Zone::Edge(edge) => {
                    self.frame_edge = Some(edge);
                    if std::mem::take(&mut self.pointer_in_content) {
                        self.dispatch_input(InputEvent::PointerLeft);
                    }
                    if let PointerEventKind::Press {
                        button: BTN_LEFT, ..
                    } = event.kind
                    {
                        self.begin_resize(edge);
                    }
                }
                Zone::Content { x, y } => {
                    self.frame_edge = None;
                    self.pointer_in_content = true;
                    match event.kind {
                        PointerEventKind::Press { .. } => self.content_grab = true,
                        PointerEventKind::Release { .. } => self.content_grab = false,
                        _ => {}
                    }
                    for input in content_input(&event.kind, x, y, factor)
                        .into_iter()
                        .flatten()
                    {
                        self.dispatch_input(input);
                    }
                }
            }
        }
        self.after_input();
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

fn key_from_keysym(keysym: Keysym) -> Key {
    match keysym {
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Escape => Key::Escape,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        _ => Key::Other,
    }
}
