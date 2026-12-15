//! 图标交出去前的样子：Wayland 的窗口图标要正方形的（xdg-toplevel-icon），X11 的窗口图标（`_NET_WM_ICON`）、
//! 托盘图标要不预乘透明度的 ARGB。

use tondo::{Canvas, Image, Rect};

/// `image` 等比缩进 `side × side`，居中，留出的地方透明。
pub(crate) fn squared(image: &Image, side: u32) -> Image {
    let longest = image.width().max(image.height()).max(1) as f32;
    let fit = |length: u32| ((length as f32 * side as f32 / longest).round() as u32).max(1);
    let scaled = image.scaled(fit(image.width()), fit(image.height()));
    let mut canvas = Canvas::new(side, side);
    let bounds = canvas.bounds();
    let origin = (
        (side - scaled.width()) as i32 / 2,
        (side - scaled.height()) as i32 / 2,
    );
    canvas.painter(bounds).draw_image(
        &scaled,
        origin,
        Rect::new(origin.0, origin.1, side as i32, side as i32),
        0.0,
    );
    canvas.image(bounds)
}

/// 给 X11 的几种大小：常用的这几档里不比原图大的，至少一档（原图很小时就是原图那么大）。
pub(crate) fn sizes(image: &Image) -> Vec<u32> {
    let longest = image.width().max(image.height()).max(1);
    let sizes: Vec<u32> = [16, 32, 64, 128]
        .into_iter()
        .filter(|side| *side <= longest)
        .collect();
    match sizes.is_empty() {
        true => vec![longest],
        false => sizes,
    }
}

/// `_NET_WM_ICON` 的内容：每种大小是宽、高，再一个像素一个数（ARGB，不预乘透明度）。
pub(crate) fn x11_icon(image: &Image) -> Vec<u32> {
    let mut data = Vec::new();
    for side in sizes(image) {
        let square = squared(image, side);
        data.extend([side, side]);
        data.extend(straight_argb(&square));
    }
    data
}

/// 一个像素一个数：透明度在最高的字节，接着红、绿、蓝，不预乘透明度。
pub(crate) fn straight_argb(image: &Image) -> impl Iterator<Item = u32> + '_ {
    image
        .premultiplied_pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[b, g, r, a]| {
            let straight = |channel: u8| match a {
                0 => 0,
                _ => ((u32::from(channel) * 255 + u32::from(a) / 2) / u32::from(a)).min(255),
            };
            u32::from(a) << 24 | straight(r) << 16 | straight(g) << 8 | straight(b)
        })
}

#[cfg(test)]
mod tests {
    use super::{sizes, squared, x11_icon};
    use tondo::Image;

    #[test]
    fn a_wide_icon_is_centred_in_a_square() {
        // 4×2 的红色横条放进 4×4：上下各空一行。
        let image = Image::from_rgba(4, 2, [255, 0, 0, 255].repeat(8)).unwrap();
        let square = squared(&image, 4);
        assert_eq!((square.width(), square.height()), (4, 4));
        let alpha = |row: usize| square.premultiplied_pixels()[row * 16 + 3];
        assert_eq!([alpha(0), alpha(1), alpha(2), alpha(3)], [0, 255, 255, 0]);
    }

    #[test]
    fn x11_gets_the_common_sizes_as_straight_argb() {
        let image = Image::from_rgba(64, 64, [0, 0, 255, 128].repeat(64 * 64)).unwrap();
        assert_eq!(sizes(&image), [16, 32, 64]);
        let property = x11_icon(&image);
        assert_eq!(&property[..2], [16, 16]);
        assert_eq!(property[2], 0x8000_00ff, "半透明的蓝，不预乘");
        assert_eq!(property.len(), 3 * 2 + 16 * 16 + 32 * 32 + 64 * 64);
        let tiny = Image::from_rgba(8, 8, vec![0; 8 * 8 * 4]).unwrap();
        assert_eq!(sizes(&tiny), [8], "比最小一档还小就用原图那么大");
    }
}
