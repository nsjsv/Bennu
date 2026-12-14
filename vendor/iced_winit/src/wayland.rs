//! Bennu 补丁：iced 的窗口设置里没有父窗口，winit 0.30 也不让改不透明区域。这里记着 iced 窗口 id 和
//! 它的 wl_surface，在同一个 wl_display 上：
//!
//! - 父窗口：子窗口建窗时把父窗口的 wl_surface 交给 winit（`with_parent_window`），vendor 的 winit
//!   在第一次提交之前发 `xdg_toplevel.set_parent`。合成器据此把子窗口当对话框——悬浮、摆在父窗口旁、
//!   保持在它上面。
//! - `wl_surface.set_opaque_region`：窗口四角擦成透明的帧，告诉合成器哪块仍不透明。
//! - 导出窗口（xdg-foreign）：同一个进程里另开 Wayland 连接的界面（设置窗口）要挂在 iced 的窗口下面，
//!   拿导出的句柄在它自己的连接上导入、设成父窗口。
//!
//! X11 上这些函数什么都不做（winit 的 X11 `parent_window` 是把窗口嵌进父窗口，不是 transient-for）。

use crate::core::Size;
use crate::core::window::Id;

/// 让 `child` 开成 `parent` 的子窗口。要在 `child` 建窗之前调（`window::open` 之后马上调），
/// `parent` 得开着：父窗口只能在第一次提交之前设，有的合成器回初始 configure 时就按它定
/// 悬浮还是平铺、给多大。
pub fn set_parent(child: Id, parent: Id) {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    imp::set_parent(child, parent);
    #[cfg(not(all(target_os = "linux", feature = "wayland")))]
    let _ = (child, parent);
}

/// 把 `window` 导出给别的 Wayland 连接当父窗口用（xdg-foreign v2），返回句柄。同一个窗口只导出一次，
/// 句柄一直有效到窗口关上。合成器不支持、不是 Wayland 窗口时没有。要等合成器回一趟句柄（一次往返），
/// 只在开那个子窗口时调。
pub fn export_toplevel(window: Id) -> Option<String> {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    return imp::export_toplevel(window);
    #[cfg(not(all(target_os = "linux", feature = "wayland")))]
    {
        let _ = window;
        None
    }
}

/// 能不能用 [`mark_corners_transparent`]：Wayland 窗口，而且拿到了建不透明区域要用的全局对象。
/// 不能时擦了角也没法告诉合成器，就不该擦。
pub fn can_mark_corners_transparent(window: Id) -> bool {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    return imp::can_mark_corners_transparent(window);
    #[cfg(not(all(target_os = "linux", feature = "wayland")))]
    {
        let _ = window;
        false
    }
}

/// 这一帧窗口四角各 `corner`×`corner`（逻辑像素）是透明的：不透明区域设成整窗减四角，随这一帧的
/// 提交生效。winit 每次 resize 都把它复原成整窗，所以每个擦角的帧都要调，在提交之前。
pub fn mark_corners_transparent(window: Id, size: Size<u32>, corner: u32) {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    imp::mark_corners_transparent(window, size, corner);
    #[cfg(not(all(target_os = "linux", feature = "wayland")))]
    let _ = (window, size, corner);
}

/// 建窗前：`id` 声明过父窗口就把父窗口交给 winit。
pub(crate) fn with_parent(
    id: Id,
    attributes: winit::window::WindowAttributes,
) -> winit::window::WindowAttributes {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    return imp::with_parent(id, attributes);
    #[cfg(not(all(target_os = "linux", feature = "wayland")))]
    {
        let _ = id;
        attributes
    }
}

pub(crate) fn window_created(id: Id, window: &winit::window::Window) {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    imp::window_created(id, window);
    #[cfg(not(all(target_os = "linux", feature = "wayland")))]
    let _ = (id, window);
}

pub(crate) fn window_closed(id: Id) {
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    imp::window_closed(id);
    #[cfg(not(all(target_os = "linux", feature = "wayland")))]
    let _ = id;
}

#[cfg(all(target_os = "linux", feature = "wayland"))]
mod imp {
    use std::ptr::NonNull;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use rustc_hash::FxHashMap;
    use wayland_client::backend::{Backend, ObjectId};
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_compositor::WlCompositor;
    use wayland_client::protocol::wl_region::WlRegion;
    use wayland_client::protocol::wl_registry::{self, WlRegistry};
    use wayland_client::protocol::wl_surface::WlSurface;
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
    };
    use wayland_protocols::xdg::foreign::zv2::client::zxdg_exported_v2::{
        self, ZxdgExportedV2,
    };
    use wayland_protocols::xdg::foreign::zv2::client::zxdg_exporter_v2::ZxdgExporterV2;
    use winit::raw_window_handle::{
        HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
        WaylandWindowHandle,
    };

    use super::{Id, Size};

    /// 只在事件循环线程上用，但 proxy 都能跨线程，用锁而不是 thread_local，不依赖调用方在哪个线程。
    static WINDOWS: Mutex<Option<WaylandWindows>> = Mutex::new(None);

    struct WaylandWindows {
        connection: Connection,
        /// 建 region 用，和 wl_compositor、wl_region 活得一样久；注册表的事件也进这个队列。
        queue: EventQueue<Globals>,
        globals: Globals,
        compositor: Option<WlCompositor>,
        exporter: Option<ZxdgExporterV2>,
        surfaces: FxHashMap<Id, WlSurface>,
        /// 导出过的窗口：销毁它就撤销导出，所以和窗口活得一样久。
        exported: FxHashMap<Id, ZxdgExportedV2>,
        /// 声明了、还没建窗的子窗口 → 父窗口；建窗时取走。
        parents: FxHashMap<Id, Id>,
    }

    /// 这个队列上收到的：导出的窗口各自的句柄。
    #[derive(Default)]
    struct Globals {
        handles: FxHashMap<ObjectId, String>,
    }

    impl Dispatch<ZxdgExportedV2, ()> for Globals {
        fn event(
            state: &mut Self,
            exported: &ZxdgExportedV2,
            event: zxdg_exported_v2::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let zxdg_exported_v2::Event::Handle { handle } = event {
                let _ = state.handles.insert(exported.id(), handle);
            }
        }
    }

    impl Dispatch<WlRegistry, GlobalListContents> for Globals {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    delegate_noop!(Globals: ignore WlCompositor);
    delegate_noop!(Globals: ignore WlRegion);
    delegate_noop!(Globals: ignore ZxdgExporterV2);

    impl WaylandWindows {
        fn connect(window: &winit::window::Window) -> Option<Self> {
            let RawDisplayHandle::Wayland(display) =
                window.display_handle().ok()?.as_raw()
            else {
                return None;
            };
            // SAFETY: 指针来自活着的 winit 窗口；wl_display 归 winit 的事件循环所有，比所有窗口活得久。
            // 外部 display 上的 Backend 不负责断开它。
            #[allow(unsafe_code)]
            let backend = unsafe {
                Backend::from_foreign_display(display.display.as_ptr().cast())
            };
            let connection = Connection::from_backend(backend);
            let (globals, queue) = registry_queue_init::<Globals>(&connection)
                .inspect_err(|error| {
                    log::warn!("list wayland globals: {error}")
                })
                .ok()?;
            let compositor = globals
                .bind::<WlCompositor, _, _>(&queue.handle(), 1..=1, ())
                .inspect_err(|error| log::warn!("bind wl_compositor: {error}"))
                .ok();
            // 只是绑上，用到导出时才发请求；合成器没有就不能给别的连接当父窗口。
            let exporter = globals
                .bind::<ZxdgExporterV2, _, _>(&queue.handle(), 1..=1, ())
                .ok();
            Some(Self {
                connection,
                queue,
                globals: Globals::default(),
                compositor,
                exporter,
                surfaces: FxHashMap::default(),
                exported: FxHashMap::default(),
                parents: FxHashMap::default(),
            })
        }

        fn wrap(
            &self,
            window: &winit::window::Window,
        ) -> Result<WlSurface, String> {
            let RawWindowHandle::Wayland(handle) = window
                .window_handle()
                .map_err(|error| error.to_string())?
                .as_raw()
            else {
                return Err("not a wayland window".to_owned());
            };
            // SAFETY: 指针是这个活着的窗口的；`window_closed` 在 winit 窗口销毁前删掉它，之后不再用。
            #[allow(unsafe_code)]
            let surface = unsafe {
                ObjectId::from_ptr(
                    WlSurface::interface(),
                    handle.surface.as_ptr().cast(),
                )
            };
            surface
                .and_then(|id| WlSurface::from_id(&self.connection, id))
                .map_err(|error| error.to_string())
        }
    }

    fn windows() -> MutexGuard<'static, Option<WaylandWindows>> {
        WINDOWS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn set_parent(child: Id, parent: Id) {
        // 没有 Wayland 窗口（X11）时没有状态，父窗口也不会是 Wayland 窗口。
        if let Some(windows) = windows().as_mut() {
            let _ = windows.parents.insert(child, parent);
        }
    }

    pub(super) fn with_parent(
        child: Id,
        attributes: winit::window::WindowAttributes,
    ) -> winit::window::WindowAttributes {
        let mut windows = windows();
        let Some(windows) = windows.as_mut() else {
            return attributes;
        };
        let parent = windows
            .parents
            .remove(&child)
            .and_then(|parent| windows.surfaces.get(&parent))
            .and_then(|surface| NonNull::new(surface.id().as_ptr().cast()));
        let Some(parent) = parent else {
            return attributes;
        };
        // SAFETY: 父窗口开着（还在表里），它的 wl_surface 在 `create_window` 返回之前一直有效。
        #[allow(unsafe_code)]
        unsafe {
            attributes.with_parent_window(Some(RawWindowHandle::Wayland(
                WaylandWindowHandle::new(parent),
            )))
        }
    }

    pub(super) fn can_mark_corners_transparent(window: Id) -> bool {
        windows().as_ref().is_some_and(|windows| {
            windows.compositor.is_some()
                && windows.surfaces.contains_key(&window)
        })
    }

    pub(super) fn mark_corners_transparent(
        window: Id,
        size: Size<u32>,
        corner: u32,
    ) {
        let mut windows = windows();
        let Some(windows) = windows.as_mut() else {
            return;
        };
        // 注册表一直在往这个队列里发全局对象增减（接显示器等），没人派发会一直攒着。
        let _ = windows.queue.dispatch_pending(&mut windows.globals);
        let (Some(compositor), Some(window)) =
            (&windows.compositor, windows.surfaces.get(&window))
        else {
            return;
        };
        let (width, height) = (size.width as i32, size.height as i32);
        let corner = corner as i32;
        // 两条交叉的长条 = 整窗减四个角。
        let region = compositor.create_region(&windows.queue.handle(), ());
        region.add(corner, 0, (width - 2 * corner).max(0), height);
        region.add(0, corner, width, (height - 2 * corner).max(0));
        window.set_opaque_region(Some(&region));
        region.destroy();
    }

    pub(super) fn export_toplevel(window: Id) -> Option<String> {
        let mut windows = windows();
        let windows = windows.as_mut()?;
        if let Some(exported) = windows.exported.get(&window) {
            return windows.globals.handles.get(&exported.id()).cloned();
        }
        let surface = windows.surfaces.get(&window)?;
        let exported = windows.exporter.as_ref()?.export_toplevel(
            surface,
            &windows.queue.handle(),
            (),
        );
        // 合成器收到请求马上回句柄。
        if let Err(error) = windows.queue.roundtrip(&mut windows.globals) {
            log::warn!("export wayland window {window:?}: {error}");
        }
        let handle = windows.globals.handles.get(&exported.id()).cloned();
        let _ = windows.exported.insert(window, exported);
        handle
    }

    pub(super) fn window_created(id: Id, window: &winit::window::Window) {
        if !matches!(
            window.window_handle().map(|handle| handle.as_raw()),
            Ok(RawWindowHandle::Wayland(_))
        ) {
            return;
        }
        let mut windows = windows();
        if windows.is_none() {
            *windows = WaylandWindows::connect(window);
        }
        let Some(windows) = windows.as_mut() else {
            return;
        };
        match windows.wrap(window) {
            Ok(surface) => {
                let _ = windows.surfaces.insert(id, surface);
            }
            Err(error) => {
                log::warn!("wrap wayland window {id:?}: {error}");
            }
        }
    }

    pub(super) fn window_closed(id: Id) {
        let mut windows = windows();
        let Some(windows) = windows.as_mut() else {
            return;
        };
        let _ = windows.surfaces.remove(&id);
        if let Some(exported) = windows.exported.remove(&id) {
            let _ = windows.globals.handles.remove(&exported.id());
            exported.destroy();
        }
        windows
            .parents
            .retain(|child, parent| *child != id && *parent != id);
    }
}
