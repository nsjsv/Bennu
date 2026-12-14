//! 画布里的一块拷进交给系统的缓冲区：画布的字节顺序就是系统要的（见 [`tondo::Canvas`]），原样拷。

use tondo::{Canvas, Rect};

/// 画布上 `region` 那块原样拷进 `target`（和画布一样宽）。
pub(crate) fn copy_region(canvas: &Canvas, region: Rect, target: &mut [u8]) {
    let stride = canvas.width() as usize * 4;
    let region = region.intersect(canvas.bounds());
    for y in region.y..region.bottom() {
        let start = y as usize * stride + region.x as usize * 4;
        let end = start + region.width as usize * 4;
        target[start..end].copy_from_slice(&canvas.pixels()[start..end]);
    }
}
