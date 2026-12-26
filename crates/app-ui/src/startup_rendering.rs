//! 启动时定下用哪块显卡、能不能用它画。起一个探针子进程真画一帧来试，结果记进缓存。

use desktop_linux::DisplayRendererGpu;
use tondo_gpu::wgpu::PowerPreference;

use crate::config::{self, RenderingGpuPreference};
use crate::startup_probe_cache::{cached_probe, probe_record};
use crate::startup_trace;

mod probe;
mod probe_process;
use probe::probe_card;
pub(crate) use probe::ProbedCard;
pub(crate) use probe_process::run_renderer_probe_process;

const MESA_VK_DEVICE_SELECT_ENV: &str = "MESA_VK_DEVICE_SELECT";
const VK_LOADER_DRIVERS_SELECT_ENV: &str = "VK_LOADER_DRIVERS_SELECT";
const WGPU_POWER_PREF_ENV: &str = "WGPU_POWER_PREF";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupRenderingBackend {
    /// 在显卡上真画出过一帧。
    Vulkan,
    /// 没有真显卡（只有 llvmpipe/lavapipe 这类 CPU 光栅器、只有 OpenGL 的老卡），或者画不出来。
    Software,
}

impl StartupRenderingBackend {
    /// 记录（探针缓存、日志）里的名字。
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::Software => "software",
        }
    }

    pub(crate) fn from_name(value: &str) -> Option<Self> {
        [Self::Vulkan, Self::Software]
            .into_iter()
            .find(|backend| backend.name() == value)
    }

    /// 能用显卡画就用显卡：放视频的窗口（转颜色、缩放一秒几十遍，CPU 画要多花一个核），开了「显卡加速」时所有窗口。
    /// 启动时没在显卡上试通的一直用 CPU。
    pub(crate) fn gpu_if_usable(self) -> tondo_ui::Rendering {
        match self {
            Self::Vulkan => tondo_ui::Rendering::Gpu,
            Self::Software => tondo_ui::Rendering::Cpu,
        }
    }
}

/// 这个进程启动时定下来的画法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StartupRendering {
    pub(crate) preference: RenderingGpuPreference,
    pub(crate) backend: StartupRenderingBackend,
}

/// 让 Vulkan 只看得见要用的那块卡的环境变量（`None` 是去掉）。别的卡的驱动不加载：独显不会被唤醒，
/// 它的库也不占内存。`display_gpu` 是画桌面的那块，设置里选高性能显卡时没有。
fn card_variables(
    display_gpu: Option<&DisplayRendererGpu>,
    power: PowerPreference,
) -> [(&'static str, Option<String>); 3] {
    [
        (
            MESA_VK_DEVICE_SELECT_ENV,
            display_gpu.map(DisplayRendererGpu::mesa_vulkan_device_select),
        ),
        (
            VK_LOADER_DRIVERS_SELECT_ENV,
            display_gpu
                .and_then(DisplayRendererGpu::vulkan_loader_driver_select)
                .map(str::to_owned),
        ),
        (WGPU_POWER_PREF_ENV, Some(power_name(power).to_owned())),
    ]
}

/// wgpu 自己认的写法，也用在探针的回话和缓存里。
pub(crate) fn power_name(power: PowerPreference) -> &'static str {
    match power {
        PowerPreference::None => "none",
        PowerPreference::LowPower => "low",
        PowerPreference::HighPerformance => "high",
    }
}

pub(crate) fn power_from_name(name: &str) -> Option<PowerPreference> {
    [
        PowerPreference::None,
        PowerPreference::LowPower,
        PowerPreference::HighPerformance,
    ]
    .into_iter()
    .find(|&power| power_name(power) == name)
}

/// 定下用哪块卡、能不能用它画，并设好本进程的环境。缓存对得上就不再试。
pub(crate) fn choose_startup_rendering() -> StartupRendering {
    let preference = config::load_app_config().rendering_gpu_preference;
    // 只读 /proc、/sys，毫秒级，不碰显卡。
    let display_gpu = match preference {
        RenderingGpuPreference::DisplayGpu => desktop_linux::detect_display_renderer_gpu(),
        RenderingGpuPreference::HighPerformanceGpu => None,
    };
    let cached = config::load_renderer_probe_cache()
        .and_then(|record| cached_probe(preference, &record, display_gpu.as_ref()));
    let card = match cached {
        Some(card) => {
            startup_trace::mark("startup_probe_cache_hit");
            card
        }
        None => {
            startup_trace::mark("startup_probe_cache_miss");
            match probe_card(preference, display_gpu.as_ref()) {
                Ok(card) => {
                    let record = probe_record(preference, card, display_gpu.as_ref());
                    if let Err(error) = config::save_renderer_probe_cache(&record) {
                        tracing::warn!(
                            target: "app_ui::startup",
                            event = "probe_cache_write_failed",
                            error = %error,
                            "failed to persist renderer probe cache"
                        );
                    }
                    card
                }
                // 没有结论就不记，下次启动再试。
                Err(reason) => {
                    tracing::warn!(
                        target: "app_ui::startup",
                        event = "renderer_probe_inconclusive",
                        %reason,
                        "could not find out whether the GPU works; painting with the CPU this time"
                    );
                    ProbedCard::UNUSABLE
                }
            }
        }
    };
    let variables = card_variables(display_gpu.as_ref(), card.power);
    bennu_subprocess::set_own_environment(
        variables
            .iter()
            .map(|(name, value)| (*name, value.as_deref())),
    );
    startup_trace::record_rendering_backend_selected(card.backend.name());
    startup_trace::mark("startup_rendering_environment_ready");
    StartupRendering {
        preference,
        backend: card.backend,
    }
}

/// 用同样的参数重新启动自己；显卡、字体这些设置由新进程自己读。
pub(crate) fn restart_current_process() -> Result<(), String> {
    use std::os::unix::process::CommandExt;

    let current_exe = std::env::current_exe()
        .map_err(|error| format!("failed to locate current executable: {error}"))?;
    let error = bennu_subprocess::outside_command(current_exe)
        .args(std::env::args_os().skip(1))
        .exec();
    Err(format!("failed to restart Bennu: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_card_that_drives_the_screen_is_visible_to_vulkan() {
        let display_gpu = DisplayRendererGpu::from_drm_ids("0x1002", "0x15bf");
        assert_eq!(
            card_variables(Some(&display_gpu), PowerPreference::LowPower),
            [
                (MESA_VK_DEVICE_SELECT_ENV, Some("1002:15bf!".to_owned())),
                (
                    VK_LOADER_DRIVERS_SELECT_ENV,
                    Some("*amd*,*radeon*".to_owned())
                ),
                (WGPU_POWER_PREF_ENV, Some("low".to_owned())),
            ]
        );
    }

    /// 选高性能显卡时哪块都看得见，由 wgpu 挑强的。
    #[test]
    fn asking_for_the_strong_card_hides_none() {
        assert_eq!(
            card_variables(None, PowerPreference::HighPerformance),
            [
                (MESA_VK_DEVICE_SELECT_ENV, None),
                (VK_LOADER_DRIVERS_SELECT_ENV, None),
                (WGPU_POWER_PREF_ENV, Some("high".to_owned())),
            ]
        );
    }
}
