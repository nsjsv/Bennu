//! 把我们的窗口挂到别的程序的窗口下面（文件选择门户请求里的 `parent_window`）：Wayland 用 xdg-foreign v2
//! 导入对方导出的句柄、设成我们顶层窗口的父窗口；X11 设 `WM_TRANSIENT_FOR`。混成器（窗口管理器）就把
//! 我们当成对方的对话框：放在它上面、跟着它。窗口库不管这件事，从窗口句柄拿到原生对象自己设
//! （拖放线程也是这样拿的）。

use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_imported_v2::{self, ZxdgImportedV2};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_importer_v2::ZxdgImporterV2;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
use x11rb::wrapper::ConnectionExt as _;

use crate::{WaylandDndWindowHandle, X11DndWindowHandle};

/// 门户给的父窗口：`wayland:<导出的句柄>`、`x11:<十六进制 XID>`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForeignParent {
    Wayland(String),
    X11(u32),
}

impl ForeignParent {
    /// 空的（调用方没有窗口，或在沙箱外拿不到）、认不出的是 `None`：照常当独立窗口。
    pub fn parse(text: &str) -> Option<Self> {
        let (kind, handle) = text.split_once(':')?;
        match kind {
            "wayland" if !handle.is_empty() => Some(Self::Wayland(handle.to_owned())),
            "x11" => {
                let digits = handle.trim_start_matches("0x").trim_start_matches("0X");
                u32::from_str_radix(digits, 16)
                    .ok()
                    .filter(|xid| *xid != 0)
                    .map(Self::X11)
            }
            _ => None,
        }
    }
}

/// 我们窗口的原生对象（从窗口库的句柄拿到的）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NativeWindow {
    Wayland(WaylandDndWindowHandle),
    X11(X11DndWindowHandle),
}

/// 挂着的父子关系。Wayland 上导入对象活着关系才在：拿着它直到窗口关掉，丢掉就解除。X11 的属性设上
/// 就在，不用拿着什么。
pub struct ForeignParentLink {
    _wayland: Option<WaylandImport>,
}

/// 设父窗口。对方窗口和我们不在同一种显示协议上（Wayland 程序给 X11 句柄等）时不设。
pub fn attach_to_foreign_parent(
    window: NativeWindow,
    parent: &ForeignParent,
) -> Result<ForeignParentLink, String> {
    match (window, parent) {
        (NativeWindow::Wayland(window), ForeignParent::Wayland(exported)) => {
            // SAFETY：句柄来自窗口库，显示连接和表面活得比这个窗口长；这里只在同一连接上建代理。
            let import = unsafe { import_wayland_parent(window, exported) }?;
            Ok(ForeignParentLink {
                _wayland: Some(import),
            })
        }
        (NativeWindow::X11(window), ForeignParent::X11(parent)) => {
            set_x11_transient_for(window.window_xid, *parent)?;
            Ok(ForeignParentLink { _wayland: None })
        }
        _ => Err("the parent window is on another display protocol".to_owned()),
    }
}

struct WaylandImport {
    connection: Connection,
    imported: ZxdgImportedV2,
    /// 导入对象的事件（对方句柄失效）排在这里，不用处理：失效了混成器自己解除关系。
    _queue: EventQueue<ImportEvents>,
}

impl Drop for WaylandImport {
    fn drop(&mut self) {
        self.imported.destroy();
        let _ = self.connection.flush();
    }
}

struct ImportEvents;

unsafe fn import_wayland_parent(
    window: WaylandDndWindowHandle,
    exported: &str,
) -> Result<WaylandImport, String> {
    let backend = unsafe { Backend::from_foreign_display(window.display_ptr as *mut _) };
    let connection = Connection::from_backend(backend);
    let surface_id =
        unsafe { ObjectId::from_ptr(WlSurface::interface(), window.surface_ptr as *mut _) }
            .map_err(|error| format!("surface: {error}"))?;
    let surface = WlSurface::from_id(&connection, surface_id)
        .map_err(|error| format!("surface proxy: {error}"))?;
    let (globals, queue) = registry_queue_init::<ImportEvents>(&connection)
        .map_err(|error| format!("registry: {error}"))?;
    let handle = queue.handle();
    let importer: ZxdgImporterV2 = globals
        .bind(&handle, 1..=1, ())
        .map_err(|error| format!("the compositor has no xdg-foreign v2: {error}"))?;
    let imported = importer.import_toplevel(exported.to_owned(), &handle, ());
    imported.set_parent_of(&surface);
    // 导入完就不要导入器了：已经导入的对象不受影响。
    importer.destroy();
    connection
        .flush()
        .map_err(|error| format!("flush: {error}"))?;
    Ok(WaylandImport {
        connection,
        imported,
        _queue: queue,
    })
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ImportEvents {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgImporterV2, ()> for ImportEvents {
    fn event(
        _: &mut Self,
        _: &ZxdgImporterV2,
        _: <ZxdgImporterV2 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgImportedV2, ()> for ImportEvents {
    fn event(
        _: &mut Self,
        _: &ZxdgImportedV2,
        _: zxdg_imported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// X11：`WM_TRANSIENT_FOR` 指向父窗口，窗口管理器就把我们当它的对话框。另开一条连接设完就关。
fn set_x11_transient_for(window: u32, parent: u32) -> Result<(), String> {
    let (connection, _) = x11rb::connect(None).map_err(|error| error.to_string())?;
    connection
        .change_property32(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_TRANSIENT_FOR,
            AtomEnum::WINDOW,
            &[parent],
        )
        .map_err(|error| error.to_string())?;
    connection.flush().map_err(|error| error.to_string())?;
    // 等服务器处理完再关连接：不然属性可能还没设上。
    connection
        .get_input_focus()
        .map_err(|error| error.to_string())?
        .reply()
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_parent_window_strings_are_parsed_by_protocol() {
        assert_eq!(
            ForeignParent::parse("wayland:abc-123"),
            Some(ForeignParent::Wayland("abc-123".to_owned()))
        );
        assert_eq!(
            ForeignParent::parse("x11:3c00007"),
            Some(ForeignParent::X11(0x3c0_0007))
        );
        assert_eq!(
            ForeignParent::parse("x11:0x3c00007"),
            Some(ForeignParent::X11(0x3c0_0007))
        );
        for unusable in ["", "wayland:", "x11:", "x11:zz", "x11:0", "mir:1"] {
            assert_eq!(ForeignParent::parse(unusable), None, "{unusable}");
        }
    }
}
