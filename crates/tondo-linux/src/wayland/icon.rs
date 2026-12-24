//! 窗口图标（xdg-toplevel-icon-v1）：应用给了图（[`tondo::Window::icon`]）就按合成器要的几种大小画成正方形的
//! 共享内存缓冲区交上去。装好的程序合成器按程序名找图标，用不着这个；合成器不支持就不管。

use smithay_client_toolkit::shm::slot::SlotPool;
use tondo::Image;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_shm;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1::{
    self, XdgToplevelIconManagerV1,
};
use wayland_protocols::xdg::toplevel_icon::v1::client::xdg_toplevel_icon_v1::{
    self, XdgToplevelIconV1,
};

use super::window::Client;
use crate::icon::squared;

pub(crate) struct Icons {
    manager: XdgToplevelIconManagerV1,
    /// 合成器说它要的大小（没说的话按图本来的大小给一份）。
    sizes: Vec<u32>,
    /// 说到一半的（`done` 以前）。
    incoming: Vec<u32>,
}

pub(crate) fn bind_icons(globals: &GlobalList, queue: &QueueHandle<Client>) -> Option<Icons> {
    let manager = globals.bind(queue, 1..=1, ()).ok()?;
    Some(Icons {
        manager,
        sizes: Vec::new(),
        incoming: Vec::new(),
    })
}

impl Client {
    /// 窗口 `index` 的图标照应用给的设上：变了才设，没给了就撤掉（合成器又按程序名找）。
    pub(crate) fn sync_icon(&mut self, index: usize) {
        let top = &mut self.windows[index];
        if top.icon_set == top.spec.icon {
            return;
        }
        top.icon_set = top.spec.icon.clone();
        let Some(icons) = &self.icons else {
            return;
        };
        let toplevel = top.window.xdg_toplevel();
        let Some(image) = &top.spec.icon else {
            icons.manager.set_icon(toplevel, None);
            return;
        };
        let sizes = match icons.sizes.is_empty() {
            true => vec![image.width().max(image.height()).max(1)],
            false => icons.sizes.clone(),
        };
        let squares: Vec<Image> = sizes.iter().map(|side| squared(image, *side)).collect();
        let bytes = squares
            .iter()
            .map(|square| square.premultiplied_pixels().len())
            .sum();
        let Ok(mut pool) = SlotPool::new(bytes, &self.shm) else {
            return;
        };
        let icon = icons.manager.create_icon(&self.queue, ());
        // 缓冲区要活到图标对象销毁以后：先设上、销毁图标对象，缓冲区随后跟着池收掉。
        let mut buffers = Vec::new();
        for square in &squares {
            let side = square.width() as i32;
            // 画布的字节顺序就是 ARGB8888，预乘透明度也正是共享内存缓冲区要的。
            let Ok((buffer, canvas)) =
                pool.create_buffer(side, side, side * 4, wl_shm::Format::Argb8888)
            else {
                continue;
            };
            canvas.copy_from_slice(square.premultiplied_pixels());
            icon.add_buffer(buffer.wl_buffer(), 1);
            buffers.push(buffer);
        }
        icons.manager.set_icon(toplevel, Some(&icon));
        icon.destroy();
    }
}

impl Dispatch<XdgToplevelIconManagerV1, ()> for Client {
    fn event(
        client: &mut Self,
        _: &XdgToplevelIconManagerV1,
        event: xdg_toplevel_icon_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(icons) = &mut client.icons else {
            return;
        };
        match event {
            xdg_toplevel_icon_manager_v1::Event::IconSize { size } => {
                icons
                    .incoming
                    .extend(u32::try_from(size).ok().filter(|size| *size > 0));
            }
            xdg_toplevel_icon_manager_v1::Event::Done => {
                icons.sizes = std::mem::take(&mut icons.incoming);
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevelIconV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &XdgToplevelIconV1,
        _: xdg_toplevel_icon_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
