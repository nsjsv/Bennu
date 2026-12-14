//! 窗口、弹出面的画布和把它交给 X 服务器的：CPU 画的经共享内存交（[`Image`]），显卡画的经显卡的面交
//! （[`GpuSurface`]）。换画法时整个换掉，新画布整面画（[`tondo::PaintTarget::fresh`]）。

use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::sync::Arc;

use tondo::{Canvas, Damage, PaintTarget, Rect};
use tondo_gpu::wgpu::rwh::{RawDisplayHandle, RawWindowHandle, XcbDisplayHandle, XcbWindowHandle};
use tondo_gpu::{GpuCanvas, GpuContext, GpuError, GpuSurface, Placement, PresentError};
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::xproto::{Gcontext, Window as XWindow};
use x11rb::xcb_ffi::XCBConnection;

use super::present::Image;
use crate::decoration::Decorated;

// 一个窗口（弹出面）一个，两种差几百字节无所谓。
#[allow(clippy::large_enum_variant)]
pub(crate) enum Output {
    Image { canvas: Canvas, image: Image },
    Gpu(GpuOutput),
}

pub(crate) struct GpuOutput {
    context: Arc<GpuContext>,
    canvas: GpuCanvas,
    surface: GpuSurface,
    /// 画布没变也要再交一次（上次没交出去）。
    stale: bool,
}

/// 交到哪个 X 窗口上、它多大、它的左上角对着画布上哪一点（没有混合器时菜单只建菜单本身那块）。
pub(crate) struct Drawable {
    pub(crate) xid: XWindow,
    pub(crate) gc: Gcontext,
    pub(crate) size: (u32, u32),
    pub(crate) origin: (i32, i32),
    /// 窗口里有透明的地方（菜单的阴影、半透明的窗口底），要混合器按透明度混。
    pub(crate) translucent: bool,
}

/// 带外框交：外框和这一帧要重交的区域（窗口坐标）。
pub(crate) struct Framed<'a> {
    pub(crate) decorated: Decorated<'a>,
    pub(crate) regions: Vec<Rect>,
}

/// 交了以后的样子。
pub(crate) enum Sent {
    /// 什么都没交、或者交完不用等。
    Done,
    /// 共享内存那块要等服务器拷完回信，回信以前不画。
    Waiting,
    /// 这次交不出去（交换链的图都被压着）：下一帧再交，画布没变也要交。
    Again,
    /// 显卡交不了画面了：调用方改用 CPU 画。
    Broken(String),
}

impl Output {
    pub(crate) fn image(depth: u8) -> Self {
        Self::Image {
            canvas: Canvas::new(1, 1),
            image: Image::new(depth),
        }
    }

    /// 用显卡 `context` 画、交到 X 窗口 `xid` 上的。窗口收掉前先收它（[`Self::destroy`]）。
    pub(crate) fn gpu(
        context: Arc<GpuContext>,
        conn: &XCBConnection,
        screen: usize,
        xid: XWindow,
    ) -> Result<Self, GpuError> {
        let missing = || GpuError::Surface("no xcb connection or window".into());
        let connection = NonNull::new(conn.get_raw_xcb_connection()).ok_or_else(missing)?;
        let window = NonZeroU32::new(xid).ok_or_else(missing)?;
        let display = RawDisplayHandle::Xcb(XcbDisplayHandle::new(Some(connection), screen as i32));
        let window = RawWindowHandle::Xcb(XcbWindowHandle::new(window));
        // 连接比所有窗口活得长；X 窗口在这个收掉以后才销毁（`destroy`）。
        let surface = unsafe { GpuSurface::new(Arc::clone(&context), display, window)? };
        Ok(Self::Gpu(GpuOutput {
            canvas: GpuCanvas::new(Arc::clone(&context), 1, 1),
            context,
            surface,
            stale: true,
        }))
    }

    /// 用的是不是这块显卡（`None` 是 CPU）。
    pub(crate) fn uses(&self, wanted: Option<&Arc<GpuContext>>) -> bool {
        match (self, wanted) {
            (Self::Image { .. }, None) => true,
            (Self::Gpu(gpu), Some(wanted)) => Arc::ptr_eq(&gpu.context, wanted),
            _ => false,
        }
    }

    /// 用哪块显卡画的（CPU 画的没有）：弹出面跟着窗口用同一种。
    pub(crate) fn context(&self) -> Option<&Arc<GpuContext>> {
        match self {
            Self::Image { .. } => None,
            Self::Gpu(gpu) => Some(&gpu.context),
        }
    }

    pub(crate) fn canvas(&mut self) -> &mut dyn PaintTarget {
        match self {
            Self::Image { canvas, .. } => canvas,
            Self::Gpu(gpu) => &mut gpu.canvas,
        }
    }

    pub(crate) fn bounds(&self) -> Rect {
        match self {
            Self::Image { canvas, .. } => canvas.bounds(),
            Self::Gpu(gpu) => gpu.canvas.bounds(),
        }
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        match self {
            Self::Image { canvas, .. } => canvas.resize(width, height),
            Self::Gpu(gpu) => gpu.canvas.resize(width, height),
        }
    }

    /// 把画布上变了的（`damage`）交到 `drawable` 上；带外框的（`framed`）放进外框里交。显卡那种每次整面交，
    /// 什么都没变时不交。
    pub(crate) fn present(
        &mut self,
        conn: &XCBConnection,
        shared: bool,
        drawable: &Drawable,
        damage: &Damage,
        framed: Option<Framed>,
    ) -> Result<Sent, ReplyOrIdError> {
        match self {
            Self::Image { canvas, image } => {
                let target = (drawable.xid, drawable.gc);
                let waits = match &framed {
                    Some(framed) => image.present_framed(conn, shared, target, canvas, framed)?,
                    None => image.present(conn, shared, target, canvas, damage, drawable.origin)?,
                };
                Ok(if waits { Sent::Waiting } else { Sent::Done })
            }
            Self::Gpu(gpu) => {
                let GpuOutput {
                    canvas,
                    surface,
                    stale,
                    ..
                } = gpu;
                let frame_changed = framed
                    .as_ref()
                    .is_some_and(|framed| !framed.regions.is_empty());
                if damage.is_empty() && !frame_changed && !*stale {
                    return Ok(Sent::Done);
                }
                let placement = match &framed {
                    Some(Framed { decorated, .. }) => Placement::Framed {
                        frame: decorated.frame,
                        border: decorated.border,
                        shadow: decorated.shadow,
                    },
                    None => Placement::Plain {
                        origin: drawable.origin,
                    },
                };
                let size = drawable.size;
                Ok(
                    match surface.render(canvas, size, drawable.translucent, placement) {
                        Ok(rendered) => {
                            rendered.present();
                            *stale = false;
                            Sent::Done
                        }
                        Err(PresentError::NotNow) => {
                            *stale = true;
                            Sent::Again
                        }
                        Err(PresentError::Broken(message)) => Sent::Broken(message),
                    },
                )
            }
        }
    }

    /// 窗口收掉时：共享的那块还给服务器，显卡的面收掉（要在 X 窗口销毁之前）。
    pub(crate) fn destroy(self, conn: &XCBConnection) {
        if let Self::Image { image, .. } = self {
            image.destroy(conn);
        }
    }
}
