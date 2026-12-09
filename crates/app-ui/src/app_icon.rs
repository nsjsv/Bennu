//! 应用窗口图标：嵌入深浅两套品牌图标。用哪套由程序按界面的深浅定（`FileBrowser::sync_window_icons`）。
//!
//! 不为了图标去同步问门户系统是深是浅：问一次要连会话总线，门户还没起来时白等满 25 ms，就卡在
//! 启动出窗口的路上（2026-12-09 对比测试里每次都是），还留下一个常驻 4 线程的异步运行时；
//! Wayland 本来就不用程序给的窗口图标。

use std::sync::LazyLock;

use iced::widget::image::Handle;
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

/// 关于页大图标的显示边长（逻辑像素）。图标固定尺寸：按视口宽度缩放时，滚动条出现/消失
/// 会改变滚动区宽度，图标跟着抖。
pub(crate) const DISPLAY_ICON_SIZE: f32 = 140.0;

/// 界面内展示用的品牌图标 Handle（如关于页）。iced 以 Handle 的 id 作图片
/// 缓存键，from_bytes 每次 Id::unique()；视图每帧重建若现场造 Handle 会
/// 让缓存永远 miss、纹理反复异步上传导致闪烁，因此这里用静态句柄保证 id 稳定。
pub(crate) fn display_icon_handle() -> Handle {
    static DISPLAY_HANDLE: LazyLock<Handle> = LazyLock::new(downscaled_display_icon);
    DISPLAY_HANDLE.clone()
}

/// 512 源图交给显卡一次缩到 140，双线性采样会漏掉图标外圈一两像素宽的描边，显示成一圈虚线。
/// 先用 Lanczos 缩到显示边长的两倍，显卡再缩时正好 2:1，细线不丢；2 倍缩放的屏幕上是 1:1。
/// 只在第一次打开关于页时解码一次。
#[allow(clippy::disallowed_methods, reason = "程序自带的图标 PNG")]
fn downscaled_display_icon() -> Handle {
    let side = (DISPLAY_ICON_SIZE * 2.0) as u32;
    let pixels = image::load_from_memory_with_format(DISPLAY_ICON_PNG, image::ImageFormat::Png)
        .expect("the bundled app icon is a valid PNG")
        .resize_exact(side, side, image::imageops::FilterType::Lanczos3)
        .into_rgba8()
        .into_raw();
    Handle::from_rgba(side, side, pixels)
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
    fn about_icon_is_handed_to_the_gpu_at_twice_its_display_size() {
        let Handle::Rgba { width, height, .. } = downscaled_display_icon() else {
            panic!("the about icon must be pre-decoded pixels");
        };
        let side = (DISPLAY_ICON_SIZE * 2.0) as u32;
        assert_eq!((width, height), (side, side));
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
