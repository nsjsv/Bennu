//! 把显卡上的图直接交给合成器：图导出成 DMA-BUF，画完的时刻放进图里（合成器读它的时候自己等）。显卡、驱动、
//! 内核缺一样就没有这一路（[`Sharing::probe`]），照旧经交换链交（[`crate::GpuSurface`]）。

use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd};
use std::sync::Arc;

use ash::{ext, khr, vk};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::ioctl::{ioctl, opcode, Opcode, Setter, Updater};
use wgpu::hal::{self, api::Vulkan};

use crate::canvas::{extent, FORMAT};

/// 开设备时要多开的扩展。
const EXTENSIONS: [&std::ffi::CStr; 3] = [
    ext::image_drm_format_modifier::NAME,
    khr::external_semaphore_fd::NAME,
    ext::queue_family_foreign::NAME,
];
/// 另外要用、设备支持时本来就开着的。
const OPENED_ANYWAY: [&std::ffi::CStr; 2] = [
    khr::external_memory_fd::NAME,
    ext::external_memory_dma_buf::NAME,
];

const DMA_BUF: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
const SYNC_FD: vk::ExternalSemaphoreHandleTypeFlags = vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD;
const VK_FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
/// 往上画、模糊时读它、测试时拷出来。
const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::TRANSFER_SRC.as_raw(),
);

/// 这块显卡能怎么导出图，和要用的几个扩展的入口。
pub(crate) struct Sharing {
    device: ash::Device,
    memory_fd: khr::external_memory_fd::Device,
    semaphore_fd: khr::external_semaphore_fd::Device,
    modifiers: ext::image_drm_format_modifier::Device,
    memories: vk::PhysicalDeviceMemoryProperties,
    queue_family: u32,
    /// 这块显卡的主节点、渲染节点的设备号。
    nodes: [u64; 2],
    /// 能往上画、能导出的排法，各有几个平面。
    layouts: Vec<(u64, u32)>,
}

/// 导出来的图：合成器拿它建缓冲区。
pub struct DmaBuf {
    pub fd: OwnedFd,
    pub modifier: u64,
    pub planes: Vec<Plane>,
    pub size: (u32, u32),
}

/// 一个平面从哪开始、一行多少字节。
pub struct Plane {
    pub offset: u32,
    pub stride: u32,
}

/// 一张能交给合成器的图。
pub(crate) struct SharedImage {
    pub(crate) texture: wgpu::Texture,
    pub(crate) dma_buf: DmaBuf,
    image: vk::Image,
    /// 画完时发信号。图销毁时一起销毁（那时显卡用完了）。
    drawn: vk::Semaphore,
    /// 合成器读完了的信号，拿回来画以前等它。
    read: vk::Semaphore,
    sharing: Arc<Sharing>,
    /// 归合成器那边了（交出去过，还没拿回来画）。
    away: bool,
    /// 我们上次画它的活，做完时能读。交出去时就做完了的没有。
    painting: Option<OwnedFd>,
}

/// 开设备：能的话连导出图要的扩展一起开。
pub(crate) fn open_device(
    adapter: &wgpu::Adapter,
    descriptor: &wgpu::DeviceDescriptor,
) -> Result<(wgpu::Device, wgpu::Queue), String> {
    let open = {
        // 只借它的底层对象开设备，不销毁。
        let hal = unsafe { adapter.as_hal::<Vulkan>() }.expect("只建了 Vulkan 的实例");
        let extensions = match can_share(&hal) {
            true => &EXTENSIONS[..],
            false => &[],
        };
        let more = Box::new(|args: hal::vulkan::CreateDeviceCallbackArgs| {
            args.extensions.extend_from_slice(extensions);
        });
        // 只多开了设备支持的扩展。
        unsafe {
            hal.open_with_callback(
                descriptor.required_features,
                &descriptor.memory_hints,
                Some(more),
            )
        }
        .map_err(|error| error.to_string())?
    };
    // 上面刚从这块显卡开出来的。
    unsafe { adapter.create_device_from_hal(open, descriptor) }.map_err(|error| error.to_string())
}

fn can_share(adapter: &hal::vulkan::Adapter) -> bool {
    let device = adapter.physical_device_capabilities();
    let mut driver = vk::PhysicalDeviceDriverProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut driver);
    let instance = adapter.shared_instance().raw_instance();
    unsafe {
        instance.get_physical_device_properties2(adapter.raw_physical_device(), &mut properties)
    };
    let version = properties.properties.api_version;
    // 画完的时刻放进图里，NVIDIA 自己的驱动不看，合成器会读到画了一半的。
    version >= vk::API_VERSION_1_2
        && driver.driver_id != vk::DriverId::NVIDIA_PROPRIETARY
        && EXTENSIONS
            .iter()
            .chain(&OPENED_ANYWAY)
            .chain(&[ext::physical_device_drm::NAME])
            .all(|extension| device.supports_extension(extension))
}

impl Sharing {
    /// 这个设备能不能导出图：真建一张小的，走一遍要用到的内核接口。
    pub(crate) fn probe(device: &wgpu::Device) -> Option<Arc<Self>> {
        let sharing = Arc::new(Self::new(device)?);
        let every: Vec<u64> = sharing.layouts.iter().map(|(layout, _)| *layout).collect();
        let tried = SharedImage::new(device, &sharing, (64, 64), &every)
            .and_then(|image| image.import_readers());
        match tried {
            Ok(()) => Some(sharing),
            Err(why) => {
                tracing::info!(%why, "the GPU cannot hand images to the compositor");
                None
            }
        }
    }

    fn new(device: &wgpu::Device) -> Option<Self> {
        // 只读它的底层对象，不销毁。
        let hal = unsafe { device.as_hal::<Vulkan>() }.expect("只建了 Vulkan 的实例");
        let opened = hal.enabled_device_extensions();
        if !EXTENSIONS.iter().all(|wanted| opened.contains(wanted)) {
            return None;
        }
        let instance = hal.shared_instance().raw_instance();
        let physical = hal.raw_physical_device();
        let mut node = vk::PhysicalDeviceDrmPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut node);
        unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
        let number = |major, minor| rustix::fs::makedev(major as u32, minor as u32);
        let layouts = layouts(instance, physical);
        (!layouts.is_empty()).then(|| Self {
            memory_fd: khr::external_memory_fd::Device::new(instance, hal.raw_device()),
            semaphore_fd: khr::external_semaphore_fd::Device::new(instance, hal.raw_device()),
            modifiers: ext::image_drm_format_modifier::Device::new(instance, hal.raw_device()),
            memories: unsafe { instance.get_physical_device_memory_properties(physical) },
            device: hal.raw_device().clone(),
            queue_family: hal.queue_family_index(),
            nodes: [
                number(node.primary_major, node.primary_minor),
                number(node.render_major, node.render_minor),
            ],
            layouts,
        })
    }

    /// 合成器用的是设备号 `device` 的显卡、收 `offered` 这些排法：两边都认的。不是同一块显卡的没有（图要经过内存倒
    /// 一遍，交换链会办）。
    pub(crate) fn layouts_shared_with(&self, device: u64, offered: &[u64]) -> Vec<u64> {
        let shared = self.layouts.iter().map(|(layout, _)| *layout);
        shared
            .filter(|layout| self.nodes.contains(&device) && offered.contains(layout))
            .collect()
    }

    /// 当合成器用的是同一块显卡、什么排法都收（测试用）。
    #[cfg(test)]
    pub(crate) fn everything(&self) -> (u64, Vec<u64>) {
        let layouts = self.layouts.iter().map(|(layout, _)| *layout);
        (self.nodes[1], layouts.collect())
    }

    /// 建好的图导出来：文件描述符、驱动挑了哪种排法、各个平面在哪。
    fn export(&self, parts: &Parts, size: (u32, u32)) -> Result<DmaBuf, vk::Result> {
        let info = vk::MemoryGetFdInfoKHR::default()
            .memory(parts.memory)
            .handle_type(DMA_BUF);
        // 这个文件描述符归我们。
        let fd = unsafe { OwnedFd::from_raw_fd(self.memory_fd.get_memory_fd(&info)?) };
        let mut chosen = vk::ImageDrmFormatModifierPropertiesEXT::default();
        unsafe {
            self.modifiers
                .get_image_drm_format_modifier_properties(parts.image, &mut chosen)?;
        }
        let modifier = chosen.drm_format_modifier;
        let known = self.layouts.iter().find(|(layout, _)| *layout == modifier);
        let (_, planes) = known.expect("驱动从给它的里面挑");
        let aspects = [
            vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_1_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_2_EXT,
            vk::ImageAspectFlags::MEMORY_PLANE_3_EXT,
        ];
        let planes = aspects[..*planes as usize].iter().map(|aspect| {
            let plane = vk::ImageSubresource {
                aspect_mask: *aspect,
                mip_level: 0,
                array_layer: 0,
            };
            let layout = unsafe { self.device.get_image_subresource_layout(parts.image, plane) };
            Plane {
                offset: layout.offset as u32,
                stride: layout.row_pitch as u32,
            }
        });
        Ok(DmaBuf {
            fd,
            modifier,
            planes: planes.collect(),
            size,
        })
    }

    fn barrier(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        barrier: vk::ImageMemoryBarrier<'_>,
        (from, to): (vk::PipelineStageFlags, vk::PipelineStageFlags),
    ) {
        // 只往正录着的命令里加一条，不结束、不销毁它。
        unsafe {
            encoder.as_hal_mut::<Vulkan, _, _>(|encoder| {
                self.device.cmd_pipeline_barrier(
                    encoder.expect("正录着的 Vulkan 命令").raw_handle(),
                    from,
                    to,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[barrier],
                );
            });
        }
    }
}

/// 建图用掉的，跟着纹理一起销毁；建到一半失败时建好的几样也收掉（空的销毁起来什么都不做）。
struct Parts {
    sharing: Arc<Sharing>,
    image: vk::Image,
    memory: vk::DeviceMemory,
    drawn: vk::Semaphore,
    read: vk::Semaphore,
}

impl Drop for Parts {
    fn drop(&mut self) {
        let device = &self.sharing.device;
        // 纹理等显卡用完它才销毁，这几样都只有它在用；设备这时还在。
        unsafe {
            device.destroy_semaphore(self.drawn, None);
            device.destroy_semaphore(self.read, None);
            device.destroy_image(self.image, None);
            device.free_memory(self.memory, None);
        }
    }
}

impl SharedImage {
    /// 建一张 `size` 那么大的，排法由驱动从 `layouts`（两边都认的）里挑：它会挑带压缩的，铺底色几乎不花时间。
    pub(crate) fn new(
        device: &wgpu::Device,
        sharing: &Arc<Sharing>,
        size: (u32, u32),
        layouts: &[u64],
    ) -> Result<Self, String> {
        let failed = |step: &'static str| move |error: vk::Result| format!("{step}: {error}");
        let raw = &sharing.device;
        let mut parts = Parts {
            sharing: Arc::clone(sharing),
            image: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            drawn: vk::Semaphore::null(),
            read: vk::Semaphore::null(),
        };
        let mut exported = vk::ExternalMemoryImageCreateInfo::default().handle_types(DMA_BUF);
        let mut listed =
            vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(layouts);
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(VK_FORMAT)
            .extent(vk::Extent3D {
                width: size.0,
                height: size.1,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(USAGE)
            .push_next(&mut exported)
            .push_next(&mut listed);
        parts.image = unsafe { raw.create_image(&info, None) }.map_err(failed("create image"))?;
        let needs = unsafe { raw.get_image_memory_requirements(parts.image) };
        let kinds = self::kinds(&sharing.memories);
        let kind = kinds
            .filter(|(index, _)| needs.memory_type_bits & (1 << index) != 0)
            .find(|(_, flags)| flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL))
            .ok_or("no video memory for a shared image")?;
        let mut exported = vk::ExportMemoryAllocateInfo::default().handle_types(DMA_BUF);
        let mut alone = vk::MemoryDedicatedAllocateInfo::default().image(parts.image);
        let memory = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(kind.0)
            .push_next(&mut exported)
            .push_next(&mut alone);
        parts.memory =
            unsafe { raw.allocate_memory(&memory, None) }.map_err(failed("allocate image"))?;
        unsafe { raw.bind_image_memory(parts.image, parts.memory, 0) }
            .map_err(failed("bind image"))?;
        let mut exported = vk::ExportSemaphoreCreateInfo::default().handle_types(SYNC_FD);
        let semaphore = vk::SemaphoreCreateInfo::default().push_next(&mut exported);
        parts.drawn =
            unsafe { raw.create_semaphore(&semaphore, None) }.map_err(failed("semaphore"))?;
        parts.read = unsafe { raw.create_semaphore(&Default::default(), None) }
            .map_err(failed("semaphore"))?;
        let dma_buf = sharing
            .export(&parts, size)
            .map_err(failed("export image"))?;
        let (image, drawn, read) = (parts.image, parts.drawn, parts.read);
        let hal_descriptor = hal::TextureDescriptor {
            label: Some("tondo window"),
            size: extent(size.0, size.1),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUses::COLOR_TARGET
                | wgpu::TextureUses::RESOURCE
                | wgpu::TextureUses::COPY_SRC,
            memory_flags: hal::MemoryFlags::empty(),
            view_formats: Vec::new(),
        };
        let descriptor = wgpu::TextureDescriptor {
            label: hal_descriptor.label,
            size: hal_descriptor.size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: hal_descriptor.dimension,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        };
        // 图照上面写的样子建的，归这个纹理，它销毁时才收掉。
        let texture = unsafe {
            let texture = device
                .as_hal::<Vulkan>()
                .expect("只建了 Vulkan 的实例")
                .texture_from_raw(image, &hal_descriptor, Some(Box::new(move || drop(parts))));
            device.create_texture_from_hal::<Vulkan>(texture, &descriptor)
        };
        Ok(Self {
            texture,
            dma_buf,
            image,
            drawn,
            read,
            sharing: Arc::clone(sharing),
            away: false,
            painting: None,
        })
    }

    /// 我们上次画它的活做完了。没做完的不能再画：显卡赶不上时不往下越积越多，等合成器的信号也还占着。
    pub(crate) fn is_painted(&self) -> bool {
        let painting = self.painting.as_ref();
        painting.is_none_or(|done| is_ready(done.as_fd(), PollFlags::IN))
    }

    /// 合成器的显卡可能还在读：让我们的显卡先等着，接下来交到 `queue` 的都排在后面。
    ///
    /// 不在这里等到没人读再画：驱动把我们自己交的每一批活都记在所有交出去过的图上，上一帧没画完时哪张看着都有人在用，
    /// 一帧只有 4 毫秒的屏幕上就会一帧隔一帧地白等。
    fn wait_for_readers(&self, queue: &wgpu::Queue) -> Result<(), String> {
        if is_ready(self.dma_buf.fd.as_fd(), PollFlags::OUT) {
            return Ok(());
        }
        self.import_readers()?;
        let wait = vk::SubmitInfo::default()
            .wait_semaphores(std::slice::from_ref(&self.read))
            .wait_dst_stage_mask(&[vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT]);
        // 往队列交活的都拿着 `Renderer` 的锁，调用方也拿着。
        unsafe {
            let queue = queue.as_hal::<Vulkan>().expect("只建了 Vulkan 的实例");
            let device = &self.sharing.device;
            device.queue_submit(queue.as_raw(), &[wait], vk::Fence::null())
        }
        .map_err(|error| format!("wait for the compositor: {error}"))
    }

    /// 现在用着它的都做完时，`read` 发信号。
    fn import_readers(&self) -> Result<(), String> {
        let users = self.dma_buf.users()?;
        let info = vk::ImportSemaphoreFdInfoKHR::default()
            .semaphore(self.read)
            .flags(vk::SemaphoreImportFlags::TEMPORARY)
            .handle_type(SYNC_FD)
            .fd(users.as_raw_fd());
        unsafe { self.sharing.semaphore_fd.import_semaphore_fd(&info) }
            .map_err(|error| format!("import the end of reading: {error}"))?;
        // 收下以后文件描述符归驱动。
        let _ = users.into_raw_fd();
        Ok(())
    }

    /// 拿回来接着画，排在 `encoder`（还没交到 `queue`）里画它的活前面。
    pub(crate) fn take_back(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), String> {
        if !std::mem::take(&mut self.away) {
            return Ok(());
        }
        self.wait_for_readers(queue)?;
        let barrier = vk::ImageMemoryBarrier::default()
            .image(self.image)
            .subresource_range(WHOLE)
            .dst_access_mask(PAINTING)
            .old_layout(vk::ImageLayout::GENERAL)
            .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .dst_queue_family_index(self.sharing.queue_family);
        // 从 `wait_for_readers` 等的那个阶段接着往下排，不然图的样子可能在合成器读完以前就转了。
        let stages = (
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
        );
        // 直接录的命令总排在这一批的最前面（wgpu 把自己的攒到最后才录）；接着说一声它现在是画布的样子，wgpu 就不
        // 会在这之前先转一次。
        self.sharing.barrier(encoder, barrier, stages);
        self.as_canvas(encoder);
        Ok(())
    }

    /// 画完了，归合成器：归属转过去的那条命令，要接在 `encoder` 后面一起交。
    pub(crate) fn give_away(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) -> wgpu::CommandBuffer {
        self.away = true;
        self.as_canvas(encoder);
        let mut handing = device.create_command_encoder(&Default::default());
        let barrier = vk::ImageMemoryBarrier::default()
            .image(self.image)
            .subresource_range(WHOLE)
            .src_access_mask(PAINTING)
            .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(self.sharing.queue_family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT);
        let stages = (
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
        );
        self.sharing.barrier(&mut handing, barrier, stages);
        handing.finish()
    }

    /// 两头转归属时图都是「往上画」的样子：它中间可能被读过（背景模糊）。
    fn as_canvas(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture: &self.texture,
                selector: None,
                state: wgpu::TextureUses::COLOR_TARGET,
            }),
        );
    }

    /// 紧接着交的那一批活做完时发信号。
    pub(crate) fn signal_when_drawn(&self, queue: &wgpu::Queue) {
        // 只挂一个信号，不碰队列别的。
        unsafe { queue.as_hal::<Vulkan>() }
            .expect("只建了 Vulkan 的实例")
            .add_signal_semaphore(self.drawn, None);
    }

    /// 那一批活交出去以后：把「什么时候画完」放进图里，合成器读它以前自己等。取走信号以后它又能再用。
    pub(crate) fn let_readers_wait(&mut self) -> Result<(), String> {
        let info = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(self.drawn)
            .handle_type(SYNC_FD);
        let drawn = unsafe { self.sharing.semaphore_fd.get_semaphore_fd(&info) }
            .map_err(|error| format!("export the end of drawing: {error}"))?;
        // 负数是已经画完了，不用等。
        self.painting = (drawn >= 0).then(|| unsafe { OwnedFd::from_raw_fd(drawn) });
        match &self.painting {
            Some(drawn) => self.dma_buf.used_until(drawn, SYNC_WRITE),
            None => Ok(()),
        }
    }
}

impl DmaBuf {
    /// 现在读它、写它的都做完时能读的文件描述符（内核 6.0 起）。
    fn users(&self) -> Result<OwnedFd, String> {
        let mut fence = SyncFile {
            flags: SYNC_WRITE,
            fd: -1,
        };
        // 照内核头文件写的那个调用、那个结构。
        unsafe { ioctl(&self.fd, Updater::<EXPORT_SYNC_FILE, _>::new(&mut fence)) }
            .map_err(|error| format!("export sync file: {error}"))?;
        Ok(unsafe { OwnedFd::from_raw_fd(fence.fd) })
    }

    /// 到 `done` 为止有人在写（读）它：别人要读（写）的先等。
    pub(crate) fn used_until(&self, done: &OwnedFd, flags: u32) -> Result<(), String> {
        let fence = SyncFile {
            flags,
            fd: done.as_raw_fd(),
        };
        // 照内核头文件写的那个调用、那个结构。
        unsafe { ioctl(&self.fd, Setter::<IMPORT_SYNC_FILE, _>::new(fence)) }
            .map_err(|error| format!("import sync file: {error}"))
    }
}

/// `fd` 现在就等到了 `event`。
pub(crate) fn is_ready(fd: BorrowedFd<'_>, event: PollFlags) -> bool {
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut polled = [PollFd::from_borrowed_fd(fd, event)];
    poll(&mut polled, Some(&now)).expect("自己的文件描述符，不等") > 0
}

/// 内核的 `struct dma_buf_import_sync_file`、`dma_buf_export_sync_file`（一个样）。
#[repr(C)]
struct SyncFile {
    flags: u32,
    fd: i32,
}

#[cfg(test)]
pub(crate) const SYNC_READ: u32 = 1;
const SYNC_WRITE: u32 = 2;
const EXPORT_SYNC_FILE: Opcode = opcode::read_write::<SyncFile>(b'b', 2);
const IMPORT_SYNC_FILE: Opcode = opcode::write::<SyncFile>(b'b', 3);

const PAINTING: vk::AccessFlags = vk::AccessFlags::from_raw(
    vk::AccessFlags::COLOR_ATTACHMENT_WRITE.as_raw()
        | vk::AccessFlags::COLOR_ATTACHMENT_READ.as_raw(),
);
const WHOLE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

fn kinds(
    memories: &vk::PhysicalDeviceMemoryProperties,
) -> impl Iterator<Item = (u32, vk::MemoryPropertyFlags)> + '_ {
    let kinds = memories.memory_types_as_slice().iter();
    (0..).zip(kinds.map(|kind| kind.property_flags))
}

/// 这块显卡的 [`VK_FORMAT`] 能往上画、能读、能导出成 DMA-BUF 的排法，各有几个平面。
fn layouts(instance: &ash::Instance, physical: vk::PhysicalDevice) -> Vec<(u64, u32)> {
    let ask = |listed: &mut vk::DrmFormatModifierPropertiesListEXT| unsafe {
        let mut properties = vk::FormatProperties2::default().push_next(listed);
        instance.get_physical_device_format_properties2(physical, VK_FORMAT, &mut properties);
    };
    let mut listed = vk::DrmFormatModifierPropertiesListEXT::default();
    ask(&mut listed);
    let count = listed.drm_format_modifier_count as usize;
    let mut supported = vec![vk::DrmFormatModifierPropertiesEXT::default(); count];
    let mut listed = vk::DrmFormatModifierPropertiesListEXT::default()
        .drm_format_modifier_properties(&mut supported);
    ask(&mut listed);
    let needed = vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND
        | vk::FormatFeatureFlags::SAMPLED_IMAGE
        | vk::FormatFeatureFlags::TRANSFER_SRC;
    let exports = |layout: u64| {
        let mut external =
            vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(DMA_BUF);
        let mut modifier = vk::PhysicalDeviceImageDrmFormatModifierInfoEXT::default()
            .drm_format_modifier(layout)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let wanted = vk::PhysicalDeviceImageFormatInfo2::default()
            .format(VK_FORMAT)
            .ty(vk::ImageType::TYPE_2D)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(USAGE)
            .push_next(&mut external)
            .push_next(&mut modifier);
        let mut memory = vk::ExternalImageFormatProperties::default();
        let mut found = vk::ImageFormatProperties2::default().push_next(&mut memory);
        let asked = unsafe {
            instance.get_physical_device_image_format_properties2(physical, &wanted, &mut found)
        };
        // 不支持这种排法时它报错：那就是不能。
        asked.is_ok()
            && memory
                .external_memory_properties
                .external_memory_features
                .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
    };
    supported
        .iter()
        .filter(|entry| entry.drm_format_modifier_tiling_features.contains(needed))
        .map(|entry| {
            let planes = entry.drm_format_modifier_plane_count;
            (entry.drm_format_modifier, planes)
        })
        .filter(|(layout, _)| exports(*layout))
        .collect()
}
