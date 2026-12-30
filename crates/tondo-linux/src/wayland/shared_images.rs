//! 显卡画好的图直接当窗口的画面交（linux-dmabuf）：合成器用哪块显卡、收哪些排法，和照显卡导出的图建缓冲区。
//! 问合成器用哪块显卡要第 4 版；更老的、没有这个协议的，照旧经交换链交。

use std::os::fd::AsFd;
use std::sync::Arc;

use smithay_client_toolkit::delegate_dmabuf;
use smithay_client_toolkit::dmabuf::{DmabufFeedback, DmabufHandler, DmabufState};
use tondo_gpu::{DmaBuf, GpuContext, ImageRing};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::{
    Flags, ZwpLinuxBufferParamsV1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1;

use super::window::Client;

/// `DRM_FORMAT_ARGB8888`：画布的字节顺序，不透明的窗口也用它（同 [`super::present`]）。
const ARGB8888: u32 = 0x3432_5241;

pub(crate) struct SharedImages {
    dmabuf: DmabufState,
    queue: QueueHandle<Client>,
    /// 合成器说了的；还没说、不支持时没有。
    accepted: Option<Accepted>,
}

/// 合成器用的显卡（设备号），和它收的 [`ARGB8888`] 的排法。
struct Accepted {
    device: u64,
    layouts: Vec<u64>,
}

/// 照一张图建的缓冲区，收掉时告诉合成器不要了。
pub(crate) struct Buffer(pub(crate) WlBuffer);

impl Drop for Buffer {
    fn drop(&mut self) {
        self.0.destroy();
    }
}

impl SharedImages {
    pub(crate) fn bind(globals: &GlobalList, queue: &QueueHandle<Client>) -> Self {
        let dmabuf = DmabufState::new(globals, queue);
        // 只有第 4 版起才说；回答在配置窗口以前就到。
        if dmabuf.version().is_some_and(|version| version >= 4) {
            dmabuf.get_default_feedback(queue).expect("刚看过是第 4 版");
        }
        Self {
            dmabuf,
            queue: queue.clone(),
            accepted: None,
        }
    }

    /// 用显卡 `context` 画、直接交给合成器的画布。两边不是同一块显卡、没有都认的排法时没有。
    pub(crate) fn ring(&self, context: &Arc<GpuContext>) -> Option<ImageRing<Buffer>> {
        let accepted = self.accepted.as_ref()?;
        ImageRing::new(context, accepted.device, &accepted.layouts)
    }

    pub(crate) fn buffer(&self, image: &DmaBuf) -> Buffer {
        let params = self
            .dmabuf
            .create_params(&self.queue)
            .expect("合成器有这个协议才走到这里");
        for (index, plane) in (0..).zip(&image.planes) {
            let fd = image.fd.as_fd();
            params.add(fd, index, plane.offset, plane.stride, image.modifier);
        }
        let (width, height) = (image.size.0 as i32, image.size.1 as i32);
        let (buffer, params) =
            params.create_immed(width, height, ARGB8888, Flags::empty(), &self.queue);
        params.destroy();
        Buffer(buffer)
    }
}

impl DmabufHandler for Client {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.shared_images.dmabuf
    }

    fn dmabuf_feedback(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &ZwpLinuxDmabufFeedbackV1,
        feedback: DmabufFeedback,
    ) {
        let table = feedback.format_table();
        let every = feedback.tranches().iter().flat_map(|part| &part.formats);
        let layouts = every
            .map(|index| &table[usize::from(*index)])
            .filter(|entry| entry.format == ARGB8888)
            .map(|entry| entry.modifier);
        self.shared_images.accepted = Some(Accepted {
            device: feedback.main_device(),
            layouts: layouts.collect(),
        });
    }

    fn created(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &ZwpLinuxBufferParamsV1,
        _: WlBuffer,
    ) {
        unreachable!("缓冲区都是当场建的（create_immed）");
    }

    fn failed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ZwpLinuxBufferParamsV1) {
        unreachable!("建完就收掉了参数对象，不会再来事件");
    }

    fn released(&mut self, _: &Connection, _: &QueueHandle<Self>, buffer: &WlBuffer) {
        for top in &mut self.windows {
            top.output.released(buffer);
            top.popups.released(buffer);
        }
    }
}

delegate_dmabuf!(Client);
