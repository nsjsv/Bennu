//! Tondo 用显卡画的那一路：[`GpuCanvas`] 和 CPU 的 [`tondo::Canvas`] 一样实现 [`tondo::PaintTarget`]，吃同一份
//! 记下的画法（[`tondo::Primitive`]），在显卡上的一张常驻纹理里只重画变了的几块；合成器收得了时直接画在交给它的图上
//! （[`ImageRing`]）。默认不用：应用开了才建设备。

mod atlas;
mod batches;
mod blur;
mod canvas;
mod context;
mod frame;
mod image_ring;
mod images;
mod layers;
mod present;
mod render;
mod shapes;
mod sharing;
mod sprites;
mod videos;

pub use canvas::GpuCanvas;
pub use context::{GpuContext, GpuError};
pub use image_ring::ImageRing;
pub use present::{GpuSurface, Placement, PresentError, Rendered};
pub use sharing::{DmaBuf, Plane};
/// 建显卡、面要用的类型（挑哪块显卡、窗口系统的句柄）。
pub use wgpu;

#[cfg(test)]
mod tests;
