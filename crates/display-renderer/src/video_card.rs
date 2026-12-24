//! 在画屏幕的那块卡上编、解视频走哪种接口：Mesa 系驱动用 VAAPI，NVIDIA 专有驱动用 NVDEC/NVENC（CUDA）。

use std::path::{Path, PathBuf};

use crate::display_render_node;

/// NVIDIA 专有驱动在 sysfs 里的驱动名。
const NVIDIA_DRIVER: &str = "nvidia";
const NVIDIA_VENDOR: &str = "0x10de";

/// 起 ffmpeg 时要带的环境变量：[`VideoCard::Cuda`] 的序号按 PCI 总线顺序数，默认顺序是「最快的在前」，
/// 可能指到别的卡。
pub const CUDA_IN_PCI_ORDER: (&str, &str) = ("CUDA_DEVICE_ORDER", "PCI_BUS_ID");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoCard {
    /// Mesa 系驱动（amdgpu、i915、xe、radeon、nouveau……）：VAAPI 开在这块卡的 render 节点上。
    Vaapi { render_node: PathBuf },
    /// NVIDIA 专有驱动，按 [`CUDA_IN_PCI_ORDER`] 数的第几块。
    Cuda { device_index: usize },
}

impl VideoCard {
    /// 正在画屏幕的那块卡。它肯定醒着；别的卡（混合显卡笔记本的独显）常断着电，碰一下就要唤醒好几秒。
    pub fn painting_the_screen() -> Option<Self> {
        Self::behind(&display_render_node()?, Path::new("/sys"))
    }

    /// 这个 render 节点背后的卡：看 sysfs 里它的驱动；NVIDIA 再按 PCI 地址数出它是第几块 NVIDIA 卡。
    /// 只读 sysfs，不打开设备，不会唤醒断电的卡。
    fn behind(render_node: &Path, sys_root: &Path) -> Option<Self> {
        let device = sys_root
            .join("class/drm")
            .join(render_node.file_name()?)
            .join("device");
        let driver = std::fs::read_link(device.join("driver")).ok()?;
        if driver.file_name()? != NVIDIA_DRIVER {
            return Some(Self::Vaapi {
                render_node: render_node.to_path_buf(),
            });
        }
        let address = std::fs::canonicalize(&device).ok()?.file_name()?.to_owned();
        let mut nvidia_cards = std::fs::read_dir(sys_root.join("bus/pci/devices"))
            .ok()?
            .flatten()
            .filter(|entry| {
                let field = |name: &str| {
                    std::fs::read_to_string(entry.path().join(name))
                        .map(|value| value.trim().to_owned())
                        .unwrap_or_default()
                };
                field("vendor") == NVIDIA_VENDOR && field("class").starts_with("0x03")
            })
            .map(|entry| entry.file_name())
            .collect::<Vec<_>>();
        nvidia_cards.sort();
        let device_index = nvidia_cards.iter().position(|card| *card == address)?;
        Some(Self::Cuda { device_index })
    }

    /// ffmpeg 里这种接口的名字：`-hwaccel` 的值，也是留在卡上的帧的像素格式。
    pub fn api(&self) -> &'static str {
        match self {
            Self::Vaapi { .. } => "vaapi",
            Self::Cuda { .. } => "cuda",
        }
    }

    /// `-init_hw_device` 的值：在这块卡上建一个叫 hw 的设备。
    pub fn device_spec(&self) -> String {
        match self {
            Self::Vaapi { render_node } => format!("vaapi=hw:{}", render_node.display()),
            Self::Cuda { device_index } => format!("cuda=hw:{device_index}"),
        }
    }

    /// 写在 `-i` 前面、让 ffmpeg 在这块卡上解码的参数。卡解不了的编码 ffmpeg 自己退回 CPU。
    pub fn decoding_arguments(&self) -> Vec<String> {
        let device = self.device_spec();
        ["-init_hw_device", &device, "-hwaccel", self.api()]
            .into_iter()
            .chain(["-hwaccel_device", "hw"])
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
#[path = "video_card_tests.rs"]
mod tests;
