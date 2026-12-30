use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::render::Renderer;
use crate::sharing::{open_device, Sharing};

/// 一块显卡：几个窗口的画布、面共用它，和往上画的（管线、图集、图片纹理只有一份）。
pub struct GpuContext {
    pub(crate) instance: wgpu::Instance,
    pub(crate) adapter: wgpu::Adapter,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) renderer: Mutex<Renderer>,
    /// 能把图直接交给合成器时有（[`crate::ImageRing`]）。
    pub(crate) sharing: Option<Arc<Sharing>>,
    /// 显卡丢了（驱动重置）或者出了错：之后画的都不可信，调用方要退回 CPU。
    lost: Arc<AtomicBool>,
}

#[derive(Debug)]
pub enum GpuError {
    /// 没有能用的 Vulkan 显卡（软件模拟的不算）。
    NoAdapter,
    Device(String),
    /// 窗口的面建不起来，或者这块显卡往上交不了画面。
    Surface(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter => write!(formatter, "no hardware Vulkan adapter"),
            Self::Device(error) => write!(formatter, "could not open the GPU: {error}"),
            Self::Surface(error) => write!(formatter, "could not present to the window: {error}"),
        }
    }
}

impl std::error::Error for GpuError {}

impl GpuContext {
    /// 建一个：只建 Vulkan 的实例，按 `power` 挑显卡（开了 GPU 的默认要强的那块），软件模拟的显卡不要
    /// （拿它整窗光栅比 CPU 路只画变了的块慢几倍）。
    pub fn new(power: wgpu::PowerPreference) -> Result<Arc<Self>, GpuError> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let adapter = futures_lite::future::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: power,
                force_fallback_adapter: false,
                compatible_surface: None,
            },
        ))
        .ok()
        .filter(|adapter| adapter.get_info().device_type != wgpu::DeviceType::Cpu)
        .ok_or(GpuError::NoAdapter)?;
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("tondo"),
            // 显卡能开多大的纹理就要多大：默认的上限 8192 盖不住横跨几块屏的窗口。
            required_limits: adapter.limits(),
            // 默认一次要一大块显存留着慢慢分，画一个小窗口也占掉一百多 MB；核显的显存就是主内存。省内存的那一档
            // 每种用途也先要 8 MB，大半空着。
            memory_hints: wgpu::MemoryHints::Manual {
                suballocated_device_memory_block_size: 1 << 20..8 << 20,
            },
            ..Default::default()
        };
        let (device, queue) = open_device(&adapter, &descriptor).map_err(GpuError::Device)?;
        let card = adapter.get_info();
        tracing::info!(name = %card.name, driver = %card.driver, "tondo paints on the GPU");
        // 出错默认直接让程序崩掉；这里记下来、让调用方退回 CPU 画，程序照常用。
        let lost = Arc::new(AtomicBool::new(false));
        let on_error = Arc::clone(&lost);
        device.on_uncaptured_error(Arc::new(move |error| {
            tracing::error!(%error, "GPU error; painting falls back to the CPU");
            on_error.store(true, Ordering::Relaxed);
        }));
        let on_lost = Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            tracing::error!(?reason, %message, "GPU lost; painting falls back to the CPU");
            on_lost.store(true, Ordering::Relaxed);
        });
        Ok(Arc::new(Self {
            renderer: Mutex::new(Renderer::new(&device, &queue)),
            sharing: Sharing::probe(&device),
            instance,
            adapter,
            device,
            queue,
            lost,
        }))
    }

    /// 用的是哪块显卡。
    pub fn adapter(&self) -> wgpu::AdapterInfo {
        self.adapter.get_info()
    }

    /// 等显卡把交上去的都画完（量一帧真正花多久、读像素以前）。
    pub fn finish(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// 显卡丢了或者出了错（见 [`GpuContext`] 的 `lost`）：别再用它画了。
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}
