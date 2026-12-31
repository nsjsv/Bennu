//! 窗口、弹出面的画布和把它交给合成器的：CPU 直接画在共享内存缓冲区上（[`Presenter`]），显卡直接画在交给合成器的图上
//! （[`ImageRing`]），合成器收不了时经交换链交（[`GpuSurface`]）。换画法时整个换掉，新画布整面画
//! （[`tondo::PaintTarget::fresh`]）。

use std::ptr::NonNull;
use std::sync::Arc;

use smithay_client_toolkit::shm::Shm;
use tondo::{Backdrop, Damage, Decorated, PaintTarget, Rect};
use tondo_gpu::wgpu::rwh::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use tondo_gpu::{GpuCanvas, GpuContext, GpuError, GpuSurface, ImageRing, Placement, Rendered};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy};

use super::present::Presenter;
use super::shared_images::{Buffer, SharedImages};

// 一个窗口（弹出面）一个，两种差几百字节无所谓。
#[allow(clippy::large_enum_variant)]
pub(crate) enum Output {
    Shm(Presenter),
    Shared {
        ring: ImageRing<Buffer>,
        /// 画布没变也要再交一次（只换了面上别的）。
        stale: bool,
    },
    Gpu(GpuOutput),
}

pub(crate) struct GpuOutput {
    context: Arc<GpuContext>,
    canvas: GpuCanvas,
    surface: GpuSurface,
    /// 画布没变也要再交一次（外框换了、上次没交出去）。
    stale: bool,
}

/// 交出去了、还没提交的一帧。
pub(crate) enum Presented {
    /// 缓冲区挂上了，提交面才生效。
    Attached(WlSurface),
    /// 显卡画好了，交出去时同时提交面。
    Rendered(WlSurface, Rendered),
}

impl Presented {
    pub(crate) fn surface(&self) -> &WlSurface {
        match self {
            Self::Attached(surface) | Self::Rendered(surface, _) => surface,
        }
    }

    /// 提交（帧回调要在这以前挂上）。
    pub(crate) fn finish(self) {
        match self {
            Self::Attached(surface) => surface.commit(),
            Self::Rendered(_, rendered) => rendered.present(),
        }
    }
}

/// 显卡交不了画面了：调用方改用 CPU 画。
pub(crate) struct Broken(pub(crate) String);

impl Output {
    pub(crate) fn shm(shm: &Shm, (width, height): (u32, u32)) -> Self {
        let mut presenter = Presenter::new(shm);
        presenter.resize(width, height);
        Self::Shm(presenter)
    }

    pub(crate) fn shared(ring: ImageRing<Buffer>) -> Self {
        Self::Shared { ring, stale: false }
    }

    /// 用显卡 `context` 画、经交换链交到 `surface` 上的。面是窗口自己的：窗口收掉前先收它（字段的先后）。
    pub(crate) fn gpu(
        context: Arc<GpuContext>,
        connection: &Connection,
        surface: &WlSurface,
        (width, height): (u32, u32),
    ) -> Result<Self, GpuError> {
        let missing = || GpuError::Surface("no libwayland handle".into());
        let display =
            NonNull::new(connection.backend().display_ptr().cast()).ok_or_else(missing)?;
        let window = NonNull::new(surface.id().as_ptr().cast()).ok_or_else(missing)?;
        let display = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display));
        let window = RawWindowHandle::Wayland(WaylandWindowHandle::new(window));
        // 连接比所有窗口活得长；面属于持有这个的窗口（弹出面），收的时候这个先收。
        let gpu_surface = unsafe { GpuSurface::new(Arc::clone(&context), display, window)? };
        Ok(Self::Gpu(GpuOutput {
            canvas: GpuCanvas::new(Arc::clone(&context), width, height),
            context,
            surface: gpu_surface,
            stale: true,
        }))
    }

    /// 用的是不是这块显卡（`None` 是 CPU）。
    pub(crate) fn uses(&self, wanted: Option<&Arc<GpuContext>>) -> bool {
        match (self, wanted) {
            (Self::Shm(_), None) => true,
            (Self::Shared { ring, .. }, Some(wanted)) => Arc::ptr_eq(ring.context(), wanted),
            (Self::Gpu(gpu), Some(wanted)) => Arc::ptr_eq(&gpu.context, wanted),
            _ => false,
        }
    }

    /// 用哪块显卡画的（CPU 画的没有）：弹出面跟着窗口用同一种。
    pub(crate) fn context(&self) -> Option<&Arc<GpuContext>> {
        match self {
            Self::Shm(_) => None,
            Self::Shared { ring, .. } => Some(ring.context()),
            Self::Gpu(gpu) => Some(&gpu.context),
        }
    }

    /// 要画一帧了，画布这一帧放在 `decorated` 这个外框里（没有就铺满）。画得了是 `true`；几张图都被合成器压着时
    /// 是 `false`，过一会儿再画。
    pub(crate) fn begin(
        &mut self,
        decorated: Option<&Decorated>,
        images: &SharedImages,
    ) -> Result<bool, Broken> {
        match self {
            Self::Shm(presenter) => Ok(presenter.begin(decorated).unwrap_or_else(|error| {
                eprintln!("要不到交画面的共享内存：{}", error.0);
                false
            })),
            Self::Gpu(_) => Ok(true),
            Self::Shared { ring, .. } => {
                let (size, placement) = placed(ring.bounds(), decorated);
                ring.begin(size, placement, |image| images.buffer(image))
                    .map_err(Broken)
            }
        }
    }

    /// 画 [`Self::begin`] 开始的那一帧：`paint` 画内容、报告变了哪几块，原样返回。
    pub(crate) fn paint(
        &mut self,
        decorated: Option<&Decorated>,
        paint: impl FnOnce(&mut dyn PaintTarget) -> Damage,
    ) -> Damage {
        match self {
            Self::Shm(presenter) => presenter.paint(decorated, paint),
            Self::Shared { ring, .. } => paint(ring),
            Self::Gpu(gpu) => paint(&mut gpu.canvas),
        }
    }

    pub(crate) fn bounds(&self) -> Rect {
        match self {
            Self::Shm(presenter) => presenter.bounds(),
            Self::Shared { ring, .. } => ring.bounds(),
            Self::Gpu(gpu) => gpu.canvas.bounds(),
        }
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        match self {
            Self::Shm(presenter) => presenter.resize(width, height),
            Self::Shared { ring, .. } => ring.resize(width, height),
            Self::Gpu(gpu) => gpu.canvas.resize(width, height),
        }
    }

    /// 外框换了、面上别的变了：画布没变也要再交一次。
    pub(crate) fn invalidate(&mut self) {
        match self {
            Self::Shm(presenter) => presenter.invalidate(),
            Self::Shared { stale, .. } => *stale = true,
            Self::Gpu(gpu) => gpu.stale = true,
        }
    }

    /// 画布没变也有要交的（外框换了、上次没交出去）。
    pub(crate) fn has_unsent(&self) -> bool {
        match self {
            Self::Shm(presenter) => presenter.has_unsent(),
            Self::Shared { stale, .. } => *stale,
            Self::Gpu(gpu) => gpu.stale,
        }
    }

    /// 合成器还了 `buffer`（共享内存的自己知道，交换链的归驱动管）。
    pub(crate) fn released(&mut self, buffer: &WlBuffer) {
        if let Self::Shared { ring, .. } = self {
            ring.released(|held| held.0 == *buffer);
        }
    }

    /// 换过大小以后还留着旧大小的缓冲区（交换链的归驱动管）。
    pub(crate) fn has_old_sizes(&self) -> bool {
        match self {
            Self::Shm(presenter) => presenter.has_old_sizes(),
            Self::Shared { ring, .. } => ring.has_old_sizes(),
            Self::Gpu(_) => false,
        }
    }

    pub(crate) fn drop_old_sizes(&mut self) {
        match self {
            Self::Shm(presenter) => presenter.drop_old_sizes(),
            Self::Shared { ring, .. } => ring.drop_old_sizes(),
            Self::Gpu(_) => {}
        }
    }

    /// 把画布（`damage` 是这一帧变了的）交到 `surface` 上（还没提交）。交不出去（缓冲区都被压着）时是
    /// `None`；`pixels` 说面上有没有透明的地方。
    pub(crate) fn present(
        &mut self,
        damage: &Damage,
        surface: &WlSurface,
        pixels: Backdrop,
        decorated: Option<Decorated>,
    ) -> Result<Option<Presented>, Broken> {
        match self {
            Self::Shm(presenter) => match presenter.present(surface) {
                Ok(()) => Ok(Some(Presented::Attached(surface.clone()))),
                Err(error) => {
                    eprintln!("交画面给合成器失败：{}", error.0);
                    Ok(None)
                }
            },
            Self::Shared { ring, stale } => {
                *stale = false;
                // 画布没变的只再提交一次，画面还是合成器手里那张。
                if !damage.is_empty() {
                    let (buffer, changed) = ring.hand_over(damage).map_err(Broken)?;
                    surface.attach(Some(&buffer.0), 0, 0);
                    for rect in changed.rects() {
                        surface.damage_buffer(rect.x, rect.y, rect.width, rect.height);
                    }
                }
                Ok(Some(Presented::Attached(surface.clone())))
            }
            Self::Gpu(gpu) => {
                let GpuOutput {
                    canvas,
                    surface: gpu_surface,
                    stale,
                    ..
                } = gpu;
                let (size, placement) = placed(canvas.bounds(), decorated.as_ref());
                let translucent = pixels != Backdrop::Opaque;
                match gpu_surface.render(canvas, size, translucent, placement) {
                    Ok(rendered) => {
                        *stale = false;
                        Ok(Some(Presented::Rendered(surface.clone(), rendered)))
                    }
                    Err(tondo_gpu::PresentError::NotNow) => {
                        *stale = true;
                        Ok(None)
                    }
                    Err(tondo_gpu::PresentError::Broken(message)) => Err(Broken(message)),
                }
            }
        }
    }
}

/// `canvas` 那么大的画布放在外框里（没有就铺满）时，面多大、怎么放。
fn placed<'a>(canvas: Rect, decorated: Option<&Decorated<'a>>) -> ((u32, u32), Placement<'a>) {
    match decorated {
        Some(decorated) => {
            let size = decorated.frame.surface_size();
            let placement = Placement::Framed {
                frame: decorated.frame,
                border: decorated.border,
                shadow: decorated.shadow,
            };
            ((size.width, size.height), placement)
        }
        None => {
            let size = (canvas.width as u32, canvas.height as u32);
            (size, Placement::Plain { origin: (0, 0) })
        }
    }
}
