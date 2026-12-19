//! 选择窗的原生窗口（Wayland 表面 / X11 窗口）：开窗后拿一次，交给拖放（别的程序把文件拖进来；Wayland
//! 上挂到进程的数据设备上，剪贴板也经它）和调用方窗口的父子关系（xdg-foreign / `WM_TRANSIENT_FOR`）。
//! 窗口库不管这两件事，拿法与主程序拖放同。
//!
//! 两样都借着窗口：Wayland 上用的是窗口库的连接和窗口的面，窗口一关就销毁了。所以都在这里办完或
//! 由这里拿着，关窗先经过 [`close_window`] 把它们放掉（从数据设备上摘下、X11 的拖放线程等它退完），
//! 再关窗口。

use desktop_linux::foreign_parent::{
    attach_to_foreign_parent, ForeignParent, ForeignParentLink, NativeWindow,
};
use desktop_linux::{
    DropAcceptance, DroppedPayload, FileDndRuntime, WaylandDataDevice, WaylandDndEvent,
    WaylandWindowDnd, WaylandWindowHandle, X11DndController, X11DndEvent, X11DndWindowHandle,
};
use iced::futures::{Stream, StreamExt};
use iced::window;
use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use crate::task::{PortalTask, Task};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::picker_session::paste::existing_items;
use crate::picker_session::SessionMessage;
use crate::{Message, PickerDaemon};

pub(crate) struct NativeWindowState {
    /// 收拖进来的文件（起不来时没有，照样能挂父窗口）。
    drops: Option<WindowDrops>,
    /// 挂在调用方窗口下面的关系：拿着直到窗口关掉。
    _parent: Option<ForeignParentLink>,
}

/// 窗口收拖放的那一头：Wayland 上挂在进程的数据设备上，X11 上一个窗口一条线程。
enum WindowDrops {
    Wayland(WaylandWindowDnd),
    X11 { _thread: FileDndRuntime },
}

impl NativeWindowState {
    /// 不带线程的拖放句柄：测试只看关窗时它有没有先被放掉。
    #[cfg(test)]
    pub(crate) fn without_thread() -> Self {
        Self {
            drops: Some(WindowDrops::X11 {
                _thread: FileDndRuntime::without_thread(),
            }),
            _parent: None,
        }
    }

    /// 桌面剪贴板（Wayland 上窗口挂上了数据设备才有）。
    pub(crate) fn clipboard(&self) -> Option<WaylandDataDevice> {
        match &self.drops {
            Some(WindowDrops::Wayland(window)) => Some(window.data_device().clone()),
            Some(WindowDrops::X11 { .. }) | None => None,
        }
    }
}

/// 开窗以后拿原生窗口（窗口建好才拿得到）。
pub(crate) fn native_window_task(window: window::Id) -> Task<Message> {
    Task::iced(
        iced::window::run(window, native_window)
            .map(move |native| Message::NativeWindowLoaded { window, native }),
    )
}

fn native_window(iced_window: &dyn iced::window::Window) -> Option<NativeWindow> {
    let display = iced_window.display_handle().ok()?.as_raw();
    let surface = iced_window.window_handle().ok()?.as_raw();
    match (display, surface) {
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) => {
            Some(NativeWindow::Wayland(WaylandWindowHandle::new(
                display.display.as_ptr() as usize,
                surface.surface.as_ptr() as usize,
            )))
        }
        (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(window)) => {
            let screen = usize::try_from(display.screen).ok()?;
            let xid = u32::try_from(window.window).ok().filter(|xid| *xid != 0)?;
            Some(NativeWindow::X11(X11DndWindowHandle::new(xid, screen)))
        }
        _ => None,
    }
}

/// 拿到了：开始收拖放；调用方给了父窗口就挂上去。挂是一次和显示服务的往返，在这里同步做完：放到
/// 别的线程去做，窗口可能在它做到一半时关掉，它就用上了已经销毁的面。
pub(crate) fn native_window_loaded(
    daemon: &mut PickerDaemon,
    window: window::Id,
    native: Option<NativeWindow>,
) -> Task<Message> {
    let parent = daemon.pending_parents.remove(&window);
    let Some(native) = native.filter(|_| daemon.windows.contains_key(&window)) else {
        return Task::none();
    };
    let parent = parent.and_then(|parent| match attach_to_foreign_parent(native, &parent) {
        Ok(link) => Some(link),
        Err(error) => {
            tracing::info!(%error, "选择窗没能挂到调用方窗口下面");
            None
        }
    });
    let (drops, dropped) = match receive_drops(window, native) {
        Ok((drops, dropped)) => (Some(drops), dropped),
        Err(error) => {
            tracing::warn!(%error, "选择窗收不了拖进来的文件");
            (None, Task::none())
        }
    };
    daemon.natives.insert(
        window,
        NativeWindowState {
            drops,
            _parent: parent,
        },
    );
    dropped
}

/// 让这个窗口收拖进来的文件（只收文件），和把拖进来的文件交给选择窗的任务。窗口摘下、线程退出时
/// 丢掉那头的发送端，任务随之结束。
fn receive_drops(
    window: window::Id,
    native: NativeWindow,
) -> Result<(WindowDrops, Task<Message>), String> {
    let (drops, payloads) = match native {
        NativeWindow::Wayland(handle) => {
            let (events, received) = tokio::sync::mpsc::unbounded_channel();
            let drops = WaylandDataDevice::connect(handle.display_ptr)
                .and_then(|device| {
                    device.attach_window(handle.surface_ptr, DropAcceptance::FilesOnly, events)
                })
                .map_err(|error| error.to_string())?;
            let payloads = received_events(received).filter_map(|event| async move {
                match event {
                    WaylandDndEvent::FilesDropped(drop) => Some(drop.payload),
                    _ => None,
                }
            });
            (WindowDrops::Wayland(drops), payloads.boxed())
        }
        NativeWindow::X11(handle) => {
            let (events, received) = tokio::sync::mpsc::unbounded_channel();
            // 选择窗不往外拖，控制器只是拖放线程离不开它。
            let drops = desktop_linux::spawn_x11_file_dnd(
                handle,
                X11DndController::new(1),
                DropAcceptance::FilesOnly,
                events,
            )
            .map_err(|error| error.to_string())?;
            let payloads = received_events(received).filter_map(|event| async move {
                match event {
                    X11DndEvent::FilesDropped(drop) => Some(drop.payload),
                    _ => None,
                }
            });
            (WindowDrops::X11 { _thread: drops }, payloads.boxed())
        }
    };
    let dropped = payloads.filter_map(move |payload| async move {
        let DroppedPayload::Files(selection) = payload else {
            return None;
        };
        let paths = selection.paths;
        // 看一眼是文件夹还是文件（阻塞，放阻塞线程）。
        let items = tokio::task::spawn_blocking(move || existing_items(paths))
            .await
            .unwrap_or_default();
        (!items.is_empty())
            .then(|| Message::Session(window, SessionMessage::ItemsDropped { items }))
    });
    Ok((drops, Task::stream(dropped)))
}

fn received_events<Event: Send + 'static>(
    received: UnboundedReceiver<Event>,
) -> impl Stream<Item = Event> + Send + 'static {
    iced::futures::stream::unfold(received, |mut received| async move {
        received.recv().await.map(|event| (event, received))
    })
}

/// 调用方给的父窗口先记着，等原生窗口拿到再挂。
pub(crate) fn remember_parent(
    daemon: &mut PickerDaemon,
    window: window::Id,
    parent: Option<ForeignParent>,
) {
    if let Some(parent) = parent {
        daemon.pending_parents.insert(window, parent);
    }
}

/// 关一个选择窗：先放掉借着它的拖放线程（等它退完）和父子关系，再关窗口。
pub(crate) fn close_window(daemon: &mut PickerDaemon, window: window::Id) -> Task<Message> {
    forget_native_window(daemon, window);
    crate::task::window(window, crate::task::WindowAction::Close)
}

/// 窗口关了（或正要关）：拖放线程、父子关系一起放掉。
pub(crate) fn forget_native_window(daemon: &mut PickerDaemon, window: window::Id) {
    daemon.natives.remove(&window);
    daemon.pending_parents.remove(&window);
}
