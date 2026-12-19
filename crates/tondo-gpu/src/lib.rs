//! Tondo 用显卡画的那一路：[`GpuCanvas`] 和 CPU 的 [`tondo::Canvas`] 一样实现 [`tondo::PaintTarget`]，吃同一份
//! 记下的画法（[`tondo::Primitive`]），在显卡上的一张常驻纹理里只重画变了的几块。默认不用：应用开了才建设备。

mod atlas;
mod blur;
mod canvas;
mod context;
mod frame;
mod images;
mod layers;
mod present;
mod render;
mod shapes;
mod sprites;
mod videos;

pub use canvas::GpuCanvas;
pub use context::{GpuContext, GpuError};
pub use present::{GpuSurface, Placement, PresentError, Rendered};
/// 建显卡、面要用的类型（挑哪块显卡、窗口系统的句柄）。
pub use wgpu;

#[cfg(test)]
mod tests;
