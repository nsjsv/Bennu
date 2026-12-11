//! Access the clipboard.
//!
//! Bennu 补丁：程序可以在 Wayland 上接管剪贴板（[`use_system_clipboard`]）。一个 Wayland 客户端在一个
//! seat 上只该有一个 `wl_data_device`：有的合成器每个客户端只留一个，后建的把先建的顶掉，聚焦以后才建
//! 的又收不到当前剪贴板。程序自己要拖放、要多种格式的剪贴板，这个设备就得归程序；iced 的文字剪贴板
//! 借用它，不再另建一个。

use crate::core::clipboard::Kind;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, OnceLock};
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::{Window, WindowId};

/// 程序自己的剪贴板（Bennu 补丁）。整个进程一份，不跟着哪个窗口。
pub trait SystemClipboard {
    /// 剪贴板或主选区里的文字。
    fn read(&self, kind: Kind) -> Option<String>;

    /// 把文字放进剪贴板或主选区。
    fn write(&mut self, kind: Kind, contents: String);
}

/// 连上一个 Wayland 显示（`wl_display`）上程序自己的剪贴板；连不上时是 `None`，剪贴板不可用。
pub type ConnectSystemClipboard =
    fn(display: NonNull<c_void>) -> Option<Box<dyn SystemClipboard>>;

static CONNECT_SYSTEM_CLIPBOARD: OnceLock<ConnectSystemClipboard> =
    OnceLock::new();

/// 在 Wayland 上用程序自己的剪贴板（Bennu 补丁）。要在起 iced 之前调：第一个 Wayland 窗口建好、
/// 第一次提交之前调 `connect`，合成器第一次把焦点给这个程序时设备已经在了。X11 上照旧。
pub fn use_system_clipboard(connect: ConnectSystemClipboard) {
    let _ = CONNECT_SYSTEM_CLIPBOARD.set(connect);
}

/// A buffer for short-term storage and transfer within and between
/// applications.
pub struct Clipboard {
    state: State,
}

enum State {
    Connected {
        clipboard: window_clipboard::Clipboard,
        // Held until drop to satisfy the safety invariants of
        // `window_clipboard::Clipboard`.
        //
        // Note that the field ordering is load-bearing.
        #[allow(dead_code)]
        window: Arc<Window>,
    },
    System(Box<dyn SystemClipboard>),
    Unavailable,
}

impl Clipboard {
    /// Creates a new [`Clipboard`] for the given window.
    pub fn connect(window: Arc<Window>) -> Clipboard {
        if let (Some(connect), Some(display)) =
            (CONNECT_SYSTEM_CLIPBOARD.get(), wayland_display(&window))
        {
            let state =
                connect(display).map_or(State::Unavailable, State::System);
            return Clipboard { state };
        }

        // SAFETY: The window handle will stay alive throughout the entire
        // lifetime of the `window_clipboard::Clipboard` because we hold
        // the `Arc<Window>` together with `State`, and enum variant fields
        // get dropped in declaration order.
        #[allow(unsafe_code)]
        let clipboard =
            unsafe { window_clipboard::Clipboard::connect(&window) };

        let state = match clipboard {
            Ok(clipboard) => State::Connected { clipboard, window },
            Err(_) => State::Unavailable,
        };

        Clipboard { state }
    }

    /// Creates a new [`Clipboard`] that isn't associated with a window.
    /// This clipboard will never contain a copied value.
    pub fn unconnected() -> Clipboard {
        Clipboard {
            state: State::Unavailable,
        }
    }

    /// Reads the current content of the [`Clipboard`] as text.
    pub fn read(&self, kind: Kind) -> Option<String> {
        match &self.state {
            State::Connected { clipboard, .. } => match kind {
                Kind::Standard => clipboard.read().ok(),
                Kind::Primary => clipboard.read_primary().and_then(Result::ok),
            },
            State::System(clipboard) => clipboard.read(kind),
            State::Unavailable => None,
        }
    }

    /// Writes the given text contents to the [`Clipboard`].
    pub fn write(&mut self, kind: Kind, contents: String) {
        match &mut self.state {
            State::Connected { clipboard, .. } => {
                let result = match kind {
                    Kind::Standard => clipboard.write(contents),
                    Kind::Primary => {
                        clipboard.write_primary(contents).unwrap_or(Ok(()))
                    }
                };

                match result {
                    Ok(()) => {}
                    Err(error) => {
                        log::warn!("error writing to clipboard: {error}");
                    }
                }
            }
            State::System(clipboard) => clipboard.write(kind, contents),
            State::Unavailable => {}
        }
    }

    /// 还没连上：没有窗口，或者连不上。程序自己的剪贴板不跟窗口，连上以后新开、关掉窗口都不换。
    pub fn is_unconnected(&self) -> bool {
        matches!(self.state, State::Unavailable)
    }

    /// Returns the identifier of the window used to create the [`Clipboard`], if any.
    pub fn window_id(&self) -> Option<WindowId> {
        match &self.state {
            State::Connected { window, .. } => Some(window.id()),
            State::System(_) | State::Unavailable => None,
        }
    }
}

fn wayland_display(window: &Window) -> Option<NonNull<c_void>> {
    match window.display_handle().ok()?.as_raw() {
        RawDisplayHandle::Wayland(display) => Some(display.display),
        _ => None,
    }
}

impl crate::core::Clipboard for Clipboard {
    fn read(&self, kind: Kind) -> Option<String> {
        self.read(kind)
    }

    fn write(&mut self, kind: Kind, contents: String) {
        self.write(kind, contents);
    }
}
