//! 探针子进程：在这台机器上真画一帧，确认主程序要用的那条渲染路能用。
//!
//! 只建出设备和窗口不够：有的驱动（QEMU 的 DRM native context 下的 Intel 核显）设备建得出来，一分配
//! 缓冲区、一提交命令就失败，主程序第一帧就崩。这里用已知底色清屏、读回来逐像素核对；驱动在半路崩了，
//! 子进程非正常退出，父进程同样当作这条路不能用。

use std::io::Write;

use desktop_linux::display_renderer::HardwareRenderingBackend;
use bennu_ui_types::Size;
use tondo::{Color, PaintTarget};
use tondo_gpu::{wgpu, GpuCanvas, GpuContext};

use super::*;

/// 底色：三个通道各不相同，读回的像素错位、通道顺序不对都看得出来。
const PROBE_BACKGROUND: Color = Color::hex(0x248a5c);
/// 每通道允许的误差：sRGB 与线性来回换算的舍入。
const PIXEL_TOLERANCE: u8 = 2;
/// 读回的不是底色：驱动报告画了，其实没画出来。
const RENDER_MISMATCH_EXIT_CODE: i32 = 3;
/// 探针画布的边长（物理像素）。
const PROBE_SIDE: u32 = 16;

/// 2026-12-20 去掉 iced 后探针改用 Tondo 的显卡那一路（`tondo_gpu`）：建设备、在显卡的画布上铺满底色、
/// 读回来逐像素核对。Tondo 只走 Vulkan，硬件只有 GL 时按软件画报告。
pub(crate) fn run_renderer_probe_process() -> Result<(), String> {
    std::env::set_var(ICED_BACKEND_ENV, "wgpu");

    let display_gpu = (std::env::var(WGPU_POWER_PREF_ENV).ok().as_deref() == Some("none"))
        .then(desktop_linux::detect_display_renderer_gpu)
        .flatten();
    if let Some(display_gpu) = display_gpu {
        std::env::set_var(
            MESA_VK_DEVICE_SELECT_ENV,
            display_gpu.mesa_vulkan_device_select(),
        );
        match display_gpu.vulkan_loader_driver_select() {
            Some(driver_select) => {
                std::env::set_var(VK_LOADER_DRIVERS_SELECT_ENV, driver_select);
            }
            None => std::env::remove_var(VK_LOADER_DRIVERS_SELECT_ENV),
        }
        // 设好设备选择和驱动过滤之后再问类型：Vulkan 只加载这块卡的驱动。
        let class = display_gpu.vulkan_class();
        emit_renderer_probe_line(
            &RendererProbeGpuSelection::from_display_gpu(&display_gpu, class).encode(),
        );
    }
    // 没有真显卡就不画：lavapipe、llvmpipe 上照样画得出来，主程序就会跑在 CPU 光栅器上。
    let (backend, wgpu_backend) =
        match desktop_linux::display_renderer::hardware_rendering_backend() {
            Some(HardwareRenderingBackend::Vulkan) => {
                (StartupRenderingBackend::Vulkan, VULKAN_BACKEND_VALUE)
            }
            Some(HardwareRenderingBackend::Gl) => (StartupRenderingBackend::Gl, GL_BACKEND_VALUE),
            None => {
                emit_renderer_probe_line(&encode_backend_line(StartupRenderingBackend::Software));
                return Ok(());
            }
        };
    std::env::set_var(WGPU_BACKEND_ENV, wgpu_backend);
    if backend == StartupRenderingBackend::Gl {
        // Tondo 的显卡那一路只有 Vulkan：只有 GL 的机器上 Tondo 照样用 CPU 画。
        emit_renderer_probe_line(&encode_backend_line(StartupRenderingBackend::Software));
        return Ok(());
    }
    let context = GpuContext::new(wgpu::PowerPreference::HighPerformance)
        .map_err(|error| error.to_string())?;
    let mut canvas = GpuCanvas::new(context, PROBE_SIDE, PROBE_SIDE);
    let bounds = canvas.bounds();
    canvas.painting().region(bounds).fill_rect(bounds, PROBE_BACKGROUND);
    let rgba = canvas.read_pixels();
    if !renders_background(&rgba, Size::new(PROBE_SIDE, PROBE_SIDE)) {
        std::process::exit(RENDER_MISMATCH_EXIT_CODE);
    }
    // 没有后端行就是 Vulkan（见 `RendererProbeReport`）。
    Ok(())
}

fn emit_renderer_probe_line(line: &str) {
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = writeln!(stdout, "{line}").and_then(|()| stdout.flush()) {
        // 父进程读不到这一行就当这条路不能用，照样能启动；记下来好排查。
        eprintln!("bennu: renderer probe could not report: {error}");
    }
}

/// 读回的整帧都是底色。
fn renders_background(rgba: &[u8], size: Size<u32>) -> bool {
    let expected = rgba8(PROBE_BACKGROUND);
    let pixel_count = size.width as usize * size.height as usize;
    let (pixels, _) = rgba.as_chunks::<4>();
    pixel_count > 0
        && rgba.len() == pixel_count * 4
        && pixels.iter().all(|pixel| {
            pixel
                .iter()
                .zip(expected)
                .all(|(&actual, expected)| actual.abs_diff(expected) <= PIXEL_TOLERANCE)
        })
}

fn rgba8(color: Color) -> [u8; 4] {
    [color.r, color.g, color.b, color.a].map(|channel| (channel * 255.0).round() as u8)
}

#[cfg(test)]
#[path = "probe_process_tests.rs"]
mod tests;
