//! 画布（预乘透明度的 RGBA）里的一块拷进交给系统的缓冲区；系统要 BGRA 的再逐像素换红蓝。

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

/// `target`（一行 `width` 个像素）里 `region` 那块逐像素换红蓝。
pub(crate) fn swap_red_and_blue(target: &mut [u8], width: usize, region: Rect) {
    for y in region.y..region.bottom() {
        let start = (y as usize * width + region.x as usize) * 4;
        let end = start + region.width as usize * 4;
        for pixel in target[start..end].as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
}
