//! 导出窗口（[`tondo::Window::export`]）：经 xdg-foreign v2 把窗口导出成句柄，别的连接（同一程序的另一个
//! 界面线程、别的程序）导入它当父窗口。句柄到了交给应用（[`InputEvent::Exported`]）。

use tondo::{InputEvent, Parent, WindowId};
use wayland_client::globals::GlobalList;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exported_v2::{self, ZxdgExportedV2};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exporter_v2::{self, ZxdgExporterV2};

use super::window::Client;

pub(crate) fn bind_exporter(
    globals: &GlobalList,
    queue: &QueueHandle<Client>,
) -> Option<ZxdgExporterV2> {
    globals.bind(queue, 1..=1, ()).ok()
}

/// 窗口导出的对象：活着句柄才有效，不要导出了、收窗口时销毁（要在窗口之前）。
#[derive(Default)]
pub(crate) struct ExportLink(Option<ZxdgExportedV2>);

impl Drop for ExportLink {
    fn drop(&mut self) {
        if let Some(exported) = self.0.take() {
            exported.destroy();
        }
    }
}

impl Client {
    /// 窗口 `index` 要导出、还没导出时导出；不要了的销毁。合成器不支持导出时什么也不做（应用收不到句柄，
    /// 别的连接里的窗口当独立的）。
    pub(crate) fn sync_export(&mut self, index: usize) {
        let top = &mut self.windows[index];
        match (top.spec.export, top.export.0.is_some(), &self.exporter) {
            (true, false, Some(exporter)) => {
                let exported = exporter.export_toplevel(top.surface(), &self.queue, top.id);
                top.export.0 = Some(exported);
            }
            (false, true, _) => top.export = ExportLink::default(),
            _ => {}
        }
    }
}

impl Dispatch<ZxdgExporterV2, ()> for Client {
    fn event(
        _: &mut Self,
        _: &ZxdgExporterV2,
        _: zxdg_exporter_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgExportedV2, WindowId> for Client {
    fn event(
        client: &mut Self,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        window: &WindowId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            client.dispatch_input(*window, InputEvent::Exported(Parent::Wayland(handle)));
        }
    }
}
