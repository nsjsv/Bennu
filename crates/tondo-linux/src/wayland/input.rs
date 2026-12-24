use std::time::Duration;

use smithay_client_toolkit::compositor::SurfaceData;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardData, KeyboardHandler, Keymap, Keysym, Modifiers as XkbModifiers, RepeatInfo,
};
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, PointerData, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, BTN_BACK,
    BTN_EXTRA, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_SIDE,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use tondo::{Axis, InputEvent, Modifiers, PointerButton, ScrollDelta, WindowId};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_pointer::{AxisSource, WlPointer};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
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
            self.keyboard = self.seats.get_keyboard(queue, &seat, None).ok();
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
            self.stop_repeat();
            if let Some(keyboard) = self.keyboard.take() {
                keyboard.release();
            }
            // 键盘拔了，合成器不再报它离开了哪个窗口。
            self.keyboard_window = None;
        }
        if capability == Capability::Pointer {
            if let Some(pointer) = self.pointer.take() {
                pointer.pointer().release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

/// 键盘来了、走了自己听，别的交给键盘库：没收到过布局表时它把「来了」整个丢掉。座位上最后用的是已经没了的虚拟键盘
/// （打字、粘贴的小工具用完就走）时，合成器先说来了、等真按键才给布局表，丢了的话这个窗口的键就一直没处交。
impl Dispatch<WlKeyboard, KeyboardData<Client>> for Client {
    fn event(
        client: &mut Self,
        keyboard: &WlKeyboard,
        event: wl_keyboard::Event,
        data: &KeyboardData<Client>,
        connection: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        match &event {
            wl_keyboard::Event::Enter {
                serial, surface, ..
            } => client.keyboard_came(surface, *serial),
            wl_keyboard::Event::Leave { surface, .. } => client.keyboard_left(surface),
            _ => {}
        }
        <SeatState as Dispatch<WlKeyboard, KeyboardData<Client>, Client>>::event(
            client, keyboard, event, data, connection, queue,
        );
    }
}

impl Client {
    /// 键盘到了某个窗口或它的弹出面上（菜单抓着输入时在菜单上）：按键交给那个窗口。只有到了窗口本身
    /// 才算它有了焦点。
    fn keyboard_came(&mut self, surface: &WlSurface, serial: u32) {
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

    fn keyboard_left(&mut self, surface: &WlSurface) {
        self.stop_repeat();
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
}

impl KeyboardHandler for Client {
    /// 来了、走了在 [`Client::keyboard_came`]、[`Client::keyboard_left`] 里管。
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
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
        self.press_serial = serial;
        self.start_repeat(&event);
        self.key_pressed(event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        let held = self.repeating.as_ref().map(|(held, _)| held.raw_code);
        if held == Some(event.raw_code) {
            self.stop_repeat();
        }
    }

    /// 按住多久开始重复、一秒几下（连上键盘时来一次）。
    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        info: RepeatInfo,
    ) {
        self.repeat_info = info;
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

    /// 布局表换了（连上键盘时也来一次）：留下文本，要查时再编（[`WaylandKeymap`]）。
    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        keymap: Keymap<'_>,
    ) {
        self.keymap.text = Some(keymap.as_string());
    }
}

/// 布局表里自己要查的：各键在拉丁字母布局里的字（[`LatinKeys`]），哪些键按住不重复（修饰键这类）。键盘库手里那份
/// 布局表不能跨线程共享、拿不出来，只能照文本另编一份，要 0.7 ms 上下；连上键盘时（开窗口那一下）不编，留着文本，
/// 第一次按键时才编，编完文本就丢。
#[derive(Default)]
pub(crate) struct WaylandKeymap {
    /// 合成器新给的、还没编的布局表。
    text: Option<String>,
    latin: LatinKeys,
    /// 按住不重复的键。
    still: Box<[xkb::Keycode]>,
}

impl WaylandKeymap {
    fn compiled(&mut self) -> &Self {
        if let Some(text) = self.text.take() {
            let context = xkb::Context::new(
                xkb::CONTEXT_NO_DEFAULT_INCLUDES | xkb::CONTEXT_NO_ENVIRONMENT_NAMES,
            );
            let keymap = xkb::Keymap::new_from_string(
                &context,
                text,
                xkb::KEYMAP_FORMAT_TEXT_V1,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            );
            *self = keymap
                .map(|keymap| Self {
                    text: None,
                    latin: LatinKeys::new(&keymap),
                    still: (keymap.min_keycode().raw()..=keymap.max_keycode().raw())
                        .map(xkb::Keycode::new)
                        .filter(|code| !keymap.key_repeats(*code))
                        .collect(),
                })
                .unwrap_or_default();
        }
        self
    }

    fn latin(&mut self, code: xkb::Keycode) -> Option<Keysym> {
        self.compiled().latin.get(code)
    }

    fn repeats(&mut self, code: xkb::Keycode) -> bool {
        !self.compiled().still.contains(&code)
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

    fn key_pressed(&mut self, event: KeyEvent) {
        let Some(window) = self.keyboard_window else {
            return;
        };
        let (keymap, code) = (&mut self.keymap, keycode(&event));
        let input = key_input(event.keysym, event.utf8, self.modifiers, || {
            keymap.latin(code)
        });
        self.dispatch_input(window, InputEvent::Key(input));
    }

    /// 按住不放的键自己重复，定时器只经参数拿 `Client`。不用键盘库的重复：它把事件循环的句柄存进键盘对象和定时器，
    /// 事件循环又拿着它们，收不掉；界面线程退出后 Wayland 连接还开着，合成器等不到关窗口，窗口留在屏幕上不动。
    /// 修饰键这类不重复的按下去不打断正在重复的键（按住退格再按 Ctrl，接着删）。
    fn start_repeat(&mut self, event: &KeyEvent) {
        let RepeatInfo::Repeat { rate, delay } = self.repeat_info else {
            return;
        };
        if !self.keymap.repeats(keycode(event)) {
            return;
        }
        self.stop_repeat();
        let gap = Duration::from_micros(1_000_000 / u64::from(rate.get()));
        let timer = Timer::from_duration(Duration::from_millis(delay.into()));
        let token = self
            .loop_handle
            .insert_source(timer, move |_, _, client| client.repeat_key(gap));
        self.repeating = token.ok().map(|token| (event.clone(), token));
    }

    fn repeat_key(&mut self, gap: Duration) -> TimeoutAction {
        let Some((event, _)) = &self.repeating else {
            return TimeoutAction::Drop;
        };
        self.key_pressed(event.clone());
        TimeoutAction::ToDuration(gap)
    }

    fn stop_repeat(&mut self) {
        if let Some((_, token)) = self.repeating.take() {
            self.loop_handle.remove(token);
        }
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
                self.press_serial = serial;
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

/// 键盘协议给的是 evdev 的键码，键盘库的键码比它大 8。
fn keycode(event: &KeyEvent) -> xkb::Keycode {
    xkb::Keycode::new(event.raw_code + 8)
}

fn button_from_code(code: u32) -> PointerButton {
    match code {
        BTN_LEFT => PointerButton::Primary,
        BTN_RIGHT => PointerButton::Secondary,
        BTN_MIDDLE => PointerButton::Middle,
        // 同一颗侧键，各家鼠标报的码不一样。
        BTN_SIDE | BTN_BACK => PointerButton::Back,
        BTN_EXTRA | BTN_FORWARD => PointerButton::Forward,
        _ => PointerButton::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::WaylandKeymap;
    use xkbcommon::xkb::{self, Keycode, Keysym};

    /// 合成器发来的布局表文本。
    fn compositor_keymap(layouts: &str) -> WaylandKeymap {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            layouts,
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("系统里有 xkeyboard-config");
        WaylandKeymap {
            text: Some(keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)),
            ..WaylandKeymap::default()
        }
    }

    /// 第一次查时照文本编，查得到别的布局里的拉丁字母。
    #[test]
    fn latin_keys_compile_from_the_compositor_keymap_text_on_first_lookup() {
        let mut keymap = compositor_keymap("ru,us");
        let key_c = Keycode::new(54);
        assert_eq!(keymap.latin(key_c), Some(Keysym::c));
        assert!(keymap.text.is_none());
        assert_eq!(keymap.latin(key_c), Some(Keysym::c));
    }

    /// 按住重不重复照布局表：字母、退格重复，修饰键不重复。
    #[test]
    fn held_keys_repeat_as_the_keymap_says() {
        let mut keymap = compositor_keymap("us");
        let (key_c, backspace, shift, ctrl) = (54, 22, 50, 37);
        assert!(keymap.repeats(Keycode::new(key_c)));
        assert!(keymap.repeats(Keycode::new(backspace)));
        assert!(!keymap.repeats(Keycode::new(shift)));
        assert!(!keymap.repeats(Keycode::new(ctrl)));
    }
}
