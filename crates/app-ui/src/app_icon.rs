//! 应用窗口图标：嵌入深浅两套品牌图标。用哪套由程序按界面的深浅定（`FileBrowser::sync_window_icons`）。
//!
//! 不为了图标去同步问门户系统是深是浅：问一次要连会话总线，门户还没起来时白等满 25 ms，就卡在
//! 启动出窗口的路上（2026-12-09 对比测试里每次都是），还留下一个常驻 4 线程的异步运行时；
//! Wayland 本来就不用程序给的窗口图标。

use std::sync::LazyLock;

use iced::window;

use bennu_theme::AppearanceMode;

const DARK_ICON_PNG: &[u8] = include_bytes!("../assets/app-icon-dark.png");
const LIGHT_ICON_PNG: &[u8] = include_bytes!("../assets/app-icon-light.png");
/// 界面展示（关于页半页大图标）用高清源；packaging hicolor 的 512px 是
/// 仓库里最大的品牌位图，放大场景必须用它而不是 128px 窗口图标。
const DISPLAY_ICON_PNG: &[u8] =
    include_bytes!("../../../packaging/linux/icons/hicolor/512x512/apps/bennu.png");

/// 界面是这种深浅时的窗口图标；解不出来就没有图标，不挡窗口创建。
pub(crate) fn window_icon(appearance: AppearanceMode) -> Option<window::Icon> {
    static DARK: LazyLock<Option<window::Icon>> =
        LazyLock::new(|| decode_window_icon(DARK_ICON_PNG));
    static LIGHT: LazyLock<Option<window::Icon>> =
        LazyLock::new(|| decode_window_icon(LIGHT_ICON_PNG));
    match appearance {
        AppearanceMode::Dark => DARK.clone(),
        AppearanceMode::Light => LIGHT.clone(),
    }
}

/// 关于页大图标的显示边长（逻辑像素）。
pub(crate) const DISPLAY_ICON_SIZE: f32 = 112.0;

/// 「关于」页的大图标。512 的源图缩到显示边长的两倍（Lanczos），屏幕上再缩时正好 2:1，外圈一两像素宽的
/// 描边不丢；2 倍缩放的屏幕上是 1:1。只在打开关于页时解码一次（设置窗口自己留着）。
#[allow(clippy::disallowed_methods, reason = "程序自带的图标 PNG")]
pub(crate) fn display_icon_image() -> Option<tondo::Image> {
    let side = (DISPLAY_ICON_SIZE * 2.0) as u32;
    let pixels = image::load_from_memory_with_format(DISPLAY_ICON_PNG, image::ImageFormat::Png)
        .ok()?
        .resize_exact(side, side, image::imageops::FilterType::Lanczos3)
        .into_rgba8()
        .into_raw();
    tondo::Image::from_rgba(side, side, pixels).ok()
}

#[allow(clippy::disallowed_methods, reason = "程序自带的图标 PNG")]
fn decode_window_icon(png: &[u8]) -> Option<window::Icon> {
    let decoded = image::load_from_memory(png).ok()?.to_rgba8();
    let (width, height) = decoded.dimensions();
    window::icon::from_rgba(decoded.into_raw(), width, height).ok()
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, reason = "测试只解自己造的、自己产出的文件")]
mod tests {
    use super::*;

    #[test]
    fn about_icon_is_decoded_at_twice_its_display_size() {
        let image = display_icon_image().expect("the bundled app icon is a valid PNG");
        let side = (DISPLAY_ICON_SIZE * 2.0) as u32;
        assert_eq!((image.width(), image.height()), (side, side));
    }

    #[test]
    fn embedded_icons_decode_to_expected_square_dimensions() {
        for png in [DARK_ICON_PNG, LIGHT_ICON_PNG] {
            let decoded = image::load_from_memory(png).expect("embedded icon must decode");
            assert_eq!((decoded.width(), decoded.height()), (128, 128));
        }
        for appearance in [AppearanceMode::Dark, AppearanceMode::Light] {
            assert!(window_icon(appearance).is_some());
        }
    }
}
