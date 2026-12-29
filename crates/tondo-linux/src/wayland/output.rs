//! 窗口、弹出面的画布和把它交给合成器的：CPU 画的拷进共享内存缓冲区（[`Presenter`]），显卡画的经显卡的
//! 面交（[`GpuSurface`]）。换画法时整个换掉，新画布整面画（[`tondo::PaintTarget::fresh`]）。

use std::ptr::NonNull;
use std::sync::Arc;

use smithay_client_toolkit::shm::Shm;
use tondo::{Backdrop, Canvas, Damage, PaintTarget, Rect};
use tondo_gpu::wgpu::rwh::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use tondo_gpu::{GpuCanvas, GpuContext, GpuError, GpuSurface, Placement, Rendered};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy};

use super::present::{PresentError, Presenter};
use crate::decoration::Decorated;

// 一个窗口（弹出面）一个，两种差几百字节无所谓。
#[allow(clippy::large_enum_variant)]
pub(crate) enum Output {
    Shm {
        canvas: Canvas,
        presenter: Presenter,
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
        Self::Shm {
            canvas: Canvas::new(width, height),
            presenter: Presenter::new(shm),
        }
    }

    /// 用显卡 `context` 画、交到 `surface` 上的。面是窗口自己的：窗口收掉前先收它（字段的先后）。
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
            (Self::Shm { .. }, None) => true,
            (Self::Gpu(gpu), Some(wanted)) => Arc::ptr_eq(&gpu.context, wanted),
            _ => false,
        }
    }

    /// 用哪块显卡画的（CPU 画的没有）：弹出面跟着窗口用同一种。
    pub(crate) fn context(&self) -> Option<&Arc<GpuContext>> {
        match self {
            Self::Shm { .. } => None,
            Self::Gpu(gpu) => Some(&gpu.context),
        }
    }

    pub(crate) fn canvas(&mut self) -> &mut dyn PaintTarget {
        match self {
            Self::Shm { canvas, .. } => canvas,
            Self::Gpu(gpu) => &mut gpu.canvas,
        }
    }

    pub(crate) fn bounds(&self) -> Rect {
        match self {
            Self::Shm { canvas, .. } => canvas.bounds(),
            Self::Gpu(gpu) => gpu.canvas.bounds(),
        }
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        match self {
            Self::Shm { canvas, .. } => canvas.resize(width, height),
            Self::Gpu(gpu) => gpu.canvas.resize(width, height),
        }
    }

    /// 外框换了：下一次整面重交。
    pub(crate) fn invalidate(&mut self) {
        match self {
            Self::Shm { presenter, .. } => presenter.invalidate(),
            Self::Gpu(gpu) => gpu.stale = true,
        }
    }

    /// 画布没变也有要交的（外框换了、上次没交出去）。
    pub(crate) fn has_unsent(&self) -> bool {
        match self {
            Self::Shm { presenter, .. } => presenter.has_unsent(),
            Self::Gpu(gpu) => gpu.stale,
        }
    }

    /// 换过大小以后还留着旧大小的缓冲区（显卡的归驱动管）。
    pub(crate) fn has_old_sizes(&self) -> bool {
        match self {
            Self::Shm { presenter, .. } => presenter.has_old_sizes(),
            Self::Gpu(_) => false,
        }
    }

    pub(crate) fn drop_old_sizes(&mut self) {
        match self {
            Self::Shm { presenter, .. } => presenter.drop_old_sizes(),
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
            Self::Shm { canvas, presenter } => {
                match presenter.present(canvas, damage, surface, decorated) {
                    Ok(()) => Ok(Some(Presented::Attached(surface.clone()))),
                    Err(PresentError::AllBuffersBusy) => Ok(None),
                    Err(PresentError::Shm(message)) => {
                        eprintln!("交画面给合成器失败：{message}");
                        Ok(None)
                    }
                }
            }
            Self::Gpu(gpu) => {
                let GpuOutput {
                    canvas,
                    surface: gpu_surface,
                    stale,
                    ..
                } = gpu;
                let (size, placement) = match decorated {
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
                        let bounds = canvas.bounds();
                        let size = (bounds.width as u32, bounds.height as u32);
                        (size, Placement::Plain { origin: (0, 0) })
                    }
                };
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
