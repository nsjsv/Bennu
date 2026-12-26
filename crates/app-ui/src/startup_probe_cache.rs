//! 渲染探针的缓存：字段原样存在配置里（`config::RendererProbeCacheRecord`），这里管什么时候算数。版本、显卡偏好、
//! 画桌面的那块卡都和记下时一样才用，任何一项对不上就重探。

use desktop_linux::DisplayRendererGpu;

use crate::config::{RendererProbeCacheRecord, RenderingGpuPreference};
use crate::startup_rendering::{power_from_name, power_name, ProbedCard, StartupRenderingBackend};

// 2:电源偏好改由 Vulkan 报告的类型决定;旧缓存按设备号表猜的,一律重探。
// 3:探针会判断有没有真显卡并记录 software;旧缓存可能把 lavapipe 记成 vulkan。
// 4:探针真画一帧读回核对,画不出来记 software;旧缓存的 vulkan/gl 没验证过能画(wlroots 系
//   合成器上旧探针的窗口尺寸还会触发协议错误,一律退到 GL)。
// 5:4 核对颜色时红蓝弄反过,好好的显卡也记成了 software。
// 6:不再记驱动过滤和设备选择,它们只看画桌面的是哪块卡,启动时现算。
const RENDERER_PROBE_CACHE_VERSION: i64 = 6;

pub(crate) fn cached_probe(
    preference: RenderingGpuPreference,
    record: &RendererProbeCacheRecord,
    display_gpu: Option<&DisplayRendererGpu>,
) -> Option<ProbedCard> {
    let same_machine = record.version == RENDERER_PROBE_CACHE_VERSION
        && record.rendering_gpu_preference == preference.config_value()
        && record.display_gpu == display_gpu.map(DisplayRendererGpu::mesa_vulkan_device_select);
    if !same_machine {
        return None;
    }
    Some(ProbedCard {
        backend: StartupRenderingBackend::from_name(&record.backend)?,
        power: power_from_name(&record.power)?,
    })
}

pub(crate) fn probe_record(
    preference: RenderingGpuPreference,
    card: ProbedCard,
    display_gpu: Option<&DisplayRendererGpu>,
) -> RendererProbeCacheRecord {
    RendererProbeCacheRecord {
        version: RENDERER_PROBE_CACHE_VERSION,
        rendering_gpu_preference: preference.config_value().to_owned(),
        display_gpu: display_gpu.map(DisplayRendererGpu::mesa_vulkan_device_select),
        backend: card.backend.name().to_owned(),
        power: power_name(card.power).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use tondo_gpu::wgpu::PowerPreference;

    use super::*;

    const DISPLAY: RenderingGpuPreference = RenderingGpuPreference::DisplayGpu;

    fn integrated() -> (DisplayRendererGpu, ProbedCard) {
        (
            DisplayRendererGpu::from_drm_ids("0x1002", "0x15bf"),
            ProbedCard {
                backend: StartupRenderingBackend::Vulkan,
                power: PowerPreference::LowPower,
            },
        )
    }

    /// 没有真显卡的机器也记下来，下次启动直接用软件画，不再探测。
    #[test]
    fn a_probed_card_is_not_probed_again() {
        let (gpu, usable) = integrated();
        let strong = ProbedCard {
            power: PowerPreference::HighPerformance,
            ..usable
        };
        for (preference, card, display_gpu) in [
            (DISPLAY, usable, Some(&gpu)),
            (DISPLAY, ProbedCard::UNUSABLE, Some(&gpu)),
            (DISPLAY, ProbedCard::UNUSABLE, None),
            (RenderingGpuPreference::HighPerformanceGpu, strong, None),
        ] {
            let record = probe_record(preference, card, display_gpu);
            assert_eq!(cached_probe(preference, &record, display_gpu), Some(card));
        }
    }

    #[test]
    fn cache_is_rejected_when_version_preference_or_gpu_changes() {
        let (gpu, card) = integrated();
        let record = probe_record(DISPLAY, card, Some(&gpu));

        let mut stale_version = record.clone();
        stale_version.version += 1;
        assert_eq!(cached_probe(DISPLAY, &stale_version, Some(&gpu)), None);

        let strong = RenderingGpuPreference::HighPerformanceGpu;
        assert_eq!(cached_probe(strong, &record, None), None);

        let other = DisplayRendererGpu::from_drm_ids("0x8086", "0x1234");
        assert_eq!(cached_probe(DISPLAY, &record, Some(&other)), None);
        assert_eq!(cached_probe(DISPLAY, &record, None), None);
    }

    /// 配置文件用户改得到：认不出的写法（以前的版本记过 `gl`）当作没有缓存。
    #[test]
    fn cache_is_rejected_for_damaged_fields() {
        let (gpu, card) = integrated();
        let record = probe_record(DISPLAY, card, Some(&gpu));
        let damaged = |damage: fn(&mut RendererProbeCacheRecord)| {
            let mut damaged = record.clone();
            damage(&mut damaged);
            cached_probe(DISPLAY, &damaged, Some(&gpu))
        };
        assert_eq!(damaged(|record| record.backend = "gl".to_owned()), None);
        assert_eq!(damaged(|record| record.power = "turbo".to_owned()), None);
    }
}
