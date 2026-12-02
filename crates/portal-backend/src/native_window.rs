//! 选择窗的原生窗口（Wayland 表面 / X11 窗口）：开窗后拿一次，交给拖放线程（别的程序把文件拖进来）和
//! 调用方窗口的父子关系（xdg-foreign / `WM_TRANSIENT_FOR`）。窗口库不管这两件事，拿法与主程序拖放同。

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use desktop_linux::foreign_parent::{
    attach_to_foreign_parent, ForeignParent, ForeignParentLink, NativeWindow,
};
use desktop_linux::{
    DropAcceptance, DroppedPayload, WaylandDndController, WaylandDndEvent, WaylandDndWindowHandle,
    X11DndController, X11DndEvent, X11DndWindowHandle,
};
use iced::futures::{SinkExt, Stream};
use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use iced::{window, Subscription, Task};

use crate::picker_session::paste::existing_items;
use crate::picker_session::SessionMessage;
use crate::{Message, PickerDaemon};

/// 拖放线程要的控制器（拖出用；选择窗不往外拖，只是拖放线程离不开它）。
#[derive(Clone)]
enum DropController {
    Wayland(Arc<WaylandDndController>),
    X11(Arc<X11DndController>),
}

pub(crate) struct NativeWindowState {
    native: NativeWindow,
    drops: DropController,
    /// 挂在调用方窗口下面的关系：拿着直到窗口关掉。
    parent: Option<Arc<ForeignParentLink>>,
}

/// 开窗以后拿原生窗口（窗口建好才拿得到）。
pub(crate) fn native_window_task(window: window::Id) -> Task<Message> {
    iced::window::run(window, native_window)
        .map(move |native| Message::NativeWindowLoaded { window, native })
}

fn native_window(iced_window: &dyn iced::window::Window) -> Option<NativeWindow> {
    let display = iced_window.display_handle().ok()?.as_raw();
    let surface = iced_window.window_handle().ok()?.as_raw();
    match (display, surface) {
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) => {
            Some(NativeWindow::Wayland(WaylandDndWindowHandle::new(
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

/// 拿到了：开始收拖放；调用方给了父窗口就挂上去（阻塞的往返放到阻塞线程）。
pub(crate) fn native_window_loaded(
    daemon: &mut PickerDaemon,
    window: window::Id,
    native: Option<NativeWindow>,
) -> Task<Message> {
    let parent = daemon.pending_parents.remove(&window);
    let Some(native) = native.filter(|_| daemon.windows.contains_key(&window)) else {
        return Task::none();
    };
    let drops = match native {
        NativeWindow::Wayland(_) => DropController::Wayland(WaylandDndController::new()),
        NativeWindow::X11(_) => DropController::X11(X11DndController::new(1)),
    };
    daemon.natives.insert(
        window,
        NativeWindowState {
            native,
            drops,
            parent: None,
        },
    );
    let Some(parent) = parent else {
        return Task::none();
    };
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || attach_to_foreign_parent(native, &parent))
                .await
                .map_err(|error| error.to_string())
                .and_then(|attached| attached)
                .map(Arc::new)
        },
        move |link| Message::ParentAttached { window, link },
    )
}

/// 挂好了（或挂不上：照常当独立窗口，记一笔）。窗口已经关了就随手丢掉。
pub(crate) fn parent_attached(
    daemon: &mut PickerDaemon,
    window: window::Id,
    link: Result<Arc<ForeignParentLink>, String>,
) {
    match link {
        Ok(link) => {
            if let Some(state) = daemon.natives.get_mut(&window) {
                state.parent = Some(link);
            }
        }
        Err(error) => tracing::info!(%error, "选择窗没能挂到调用方窗口下面"),
    }
}

/// 每个拿到原生窗口的选择窗一份拖放线程（只收文件）。
pub(crate) fn drop_subscriptions(daemon: &PickerDaemon) -> Vec<Subscription<Message>> {
    daemon
        .natives
        .iter()
        .map(|(window, state)| {
            Subscription::run_with(
                DropWatch {
                    window: *window,
                    native: state.native,
                    drops: state.drops.clone(),
                },
                dropped_files,
            )
        })
        .collect()
}

struct DropWatch {
    window: window::Id,
    native: NativeWindow,
    drops: DropController,
}

impl Hash for DropWatch {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.window.hash(state);
        self.native.hash(state);
        match &self.drops {
            DropController::Wayland(controller) => controller.id().hash(state),
            DropController::X11(controller) => controller.id().hash(state),
        }
    }
}

fn dropped_files(watch: &DropWatch) -> impl Stream<Item = Message> + 'static {
    let window = watch.window;
    let native = watch.native;
    let drops = watch.drops.clone();
    iced::stream::channel(8, async move |mut output| {
        let (sender, mut payloads) = tokio::sync::mpsc::unbounded_channel::<DroppedPayload>();
        // 线程句柄活到流结束：订阅撤掉（窗口关了）时一起停。
        let runtime = match (native, drops) {
            (NativeWindow::Wayland(handle), DropController::Wayland(controller)) => {
                let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
                let runtime = desktop_linux::spawn_wayland_file_dnd(
                    handle,
                    controller,
                    DropAcceptance::FilesOnly,
                    events,
                )
                .map_err(|error| error.to_string());
                tokio::spawn(async move {
                    while let Some(event) = received.recv().await {
                        if let WaylandDndEvent::FilesDropped(drop) = event {
                            let _ = sender.send(drop.payload);
                        }
                    }
                });
                runtime
            }
            (NativeWindow::X11(handle), DropController::X11(controller)) => {
                let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
                let runtime = desktop_linux::spawn_x11_file_dnd(
                    handle,
                    controller,
                    DropAcceptance::FilesOnly,
                    events,
                )
                .map_err(|error| error.to_string());
                tokio::spawn(async move {
                    while let Some(event) = received.recv().await {
                        if let X11DndEvent::FilesDropped(drop) = event {
                            let _ = sender.send(drop.payload);
                        }
                    }
                });
                runtime
            }
            _ => Err("the window and its drop controller disagree".to_owned()),
        };
        let _runtime = match runtime {
            Ok(runtime) => runtime,
            Err(error) => {
                tracing::warn!(%error, "选择窗收不了拖进来的文件");
                iced::futures::future::pending::<()>().await;
                return;
            }
        };
        while let Some(payload) = payloads.recv().await {
            let DroppedPayload::Files(selection) = payload else {
                continue;
            };
            let paths = selection.paths;
            // 看一眼是文件夹还是文件（阻塞，放阻塞线程）。
            let items = tokio::task::spawn_blocking(move || existing_items(paths))
                .await
                .unwrap_or_default();
            if items.is_empty() {
                continue;
            }
            let dropped = Message::Session(window, SessionMessage::ItemsDropped { items });
            if output.send(dropped).await.is_err() {
                return;
            }
        }
        iced::futures::future::pending::<()>().await;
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

/// 窗口关了：拖放线程（订阅随之撤掉）、父子关系一起放掉。
pub(crate) fn forget_native_window(daemon: &mut PickerDaemon, window: window::Id) {
    daemon.natives.remove(&window);
    daemon.pending_parents.remove(&window);
}
