use super::*;
use crate::ImageRing;
use ash::{khr, vk};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use tondo::Damage;
use wgpu::hal::api::Vulkan;

const CONTENT: Size = Size {
    width: 200,
    height: 120,
};
const SURFACE: (u32, u32) = (248, 168);

/// 合成器那边的缓冲区只有个号。
type Ring = ImageRing<u32>;

fn ring(context: &Arc<GpuContext>) -> Option<Ring> {
    let Some(sharing) = &context.sharing else {
        eprintln!("这块显卡不能把图直接交出去，跳过");
        return None;
    };
    let (device, layouts) = sharing.everything();
    let mut ring = Ring::new(context, device, &layouts).expect("自己的显卡、自己的排法");
    ring.resize(CONTENT.width, CONTENT.height);
    Some(ring)
}

fn frame() -> Frame {
    let geometry = FrameGeometry {
        margin: 24,
        radius: 14.0,
        sigma: 10.0,
        offset: 4,
        border: 1.0,
    };
    Frame::new(CONTENT, geometry)
}

const BORDER: Color = Color::rgba(0.0, 0.0, 0.0, 0.2);
const SHADOW: Color = Color::rgba(0.0, 0.0, 0.0, 0.4);

/// 第 `step` 帧的内容：四个角上都有东西，一块玻璃、一个淡着的组，和一条跟着 `step` 变的，压着左上角。
fn content(painter: &mut Painter, step: i32) {
    painter.clear(Rect::new(0, 0, 200, 120), Color::hex(0xf4f1ea));
    painter.fill_rect(Rect::new(0, 0, 200, 30), Color::hex(0x3a86ff));
    painter.fill_rect(Rect::new(150, 60, 50, 60), Color::hex(0xe76f51));
    painter.fill_rounded_rect(
        Rect::new(-4 + step * 9, 3, 40, 20),
        6.0,
        Color::hex(0x2a9d8f),
    );
    painter.blur_behind(Rect::new(90, 20, 60, 40), 10.0, Frost::new(4.0));
    let faded = Rect::new(20, 70, 90, 40);
    painter.faded(faded, 0.6, |inside| {
        inside.fill_rounded_rect(faded, 12.0, Color::hex(0x8338ec));
        inside.fill_rect(faded.inset(8), Color::hex(0xffffff));
    });
}

/// 第 `step` 帧和上一帧比变了的：那一条新旧位置。
fn changed(step: i32) -> Damage {
    let mut damage = Damage::default();
    let strip = Rect::new(-4 + (step - 1) * 9, 3, 49, 20);
    damage.add(strip.intersect(Rect::new(0, 0, 200, 120)));
    damage
}

/// 碰到玻璃要读的一圈的，整圈画。
fn with_glass(mut regions: Damage) -> Damage {
    let glass = Rect::new(90, 20, 60, 40);
    let read = glass.inset(-tondo::blur_reach(4.0));
    let read = read.intersect(Rect::new(0, 0, 200, 120));
    regions.absorb(&[(read, read)]);
    regions
}

/// 像框架那样画一帧：新的整面画，不然只画变了的和缺的。
fn draw(ring: &mut Ring, frame: &Frame, step: i32, next: &mut u32) -> Option<(u32, Damage)> {
    let placement = Placement::Framed {
        frame,
        border: BORDER,
        shadow: SHADOW,
    };
    let ready = ring.begin(SURFACE, placement, |_| {
        *next += 1;
        *next
    });
    if !ready.expect("显卡好好的") {
        return None;
    }
    let mut damage = changed(step);
    if ring.fresh() {
        damage = Damage::default();
        damage.add(ring.bounds());
    }
    let mut regions = damage.clone();
    for missing in ring.missing() {
        regions.add(*missing);
    }
    let (damage, regions) = (with_glass(damage), with_glass(regions));
    let mut painting = ring.painting();
    for region in regions.rects() {
        content(&mut painting.region(*region), step);
    }
    drop(painting);
    let (buffer, shown) = ring.hand_over(&damage).expect("显卡好好的");
    Some((*buffer, shown))
}

fn expected(frame: &Frame, step: i32) -> Vec<u8> {
    let mut cpu = Canvas::new(CONTENT.width, CONTENT.height);
    whole(&mut cpu, |painter| content(painter, step));
    let mut pixels = vec![0; (SURFACE.0 * SURFACE.1 * 4) as usize];
    let surface = Rect::new(0, 0, SURFACE.0 as i32, SURFACE.1 as i32);
    frame.compose_margins(surface, &mut pixels, SHADOW);
    frame.compose(&cpu, cpu.bounds(), &mut pixels, BORDER, SHADOW);
    pixels
}

/// 每一帧交出去的都是完整的一帧（连外框），不管轮到的那张有多旧。
#[test]
fn every_image_handed_over_is_the_whole_frame() {
    let Some(context) = context() else {
        return;
    };
    let Some(mut ring) = ring(&context) else {
        return;
    };
    let frame = frame();
    let mut buffers = 0;
    let mut shown: Vec<u32> = Vec::new();
    for step in 0..9 {
        // 合成器手里留着最近两张。
        if shown.len() > 2 {
            let oldest = shown.remove(0);
            ring.released(|buffer| *buffer == oldest);
        }
        let (buffer, damage) = draw(&mut ring, &frame, step, &mut buffers).expect("有空的");
        shown.push(buffer);
        let everything = Rect::new(0, 0, SURFACE.0 as i32, SURFACE.1 as i32);
        assert_eq!(damage.bounds() == everything, step == 0, "第 {step} 帧");
        let pixels = ring.read_current();
        assert_close_sized(&expected(&frame, step), &pixels, SURFACE.0, 2);
    }
    assert_eq!(buffers, 3, "两张在合成器手里，一张在画");
}

/// 合成器压着的不碰：都压着时不画，还了一张就接着在那张上画。
#[test]
fn held_images_are_left_alone() {
    let Some(context) = context() else {
        return;
    };
    let Some(mut ring) = ring(&context) else {
        return;
    };
    let frame = frame();
    let mut buffers = 0;
    for step in 0..4 {
        let (buffer, _) = draw(&mut ring, &frame, step, &mut buffers).expect("再建一张");
        assert_eq!(buffer, step as u32 + 1);
    }
    assert!(draw(&mut ring, &frame, 4, &mut buffers).is_none());
    context.finish();
    ring.released(|buffer| *buffer == 2);
    let (buffer, _) = draw(&mut ring, &frame, 4, &mut buffers).expect("还了一张");
    assert_eq!(buffer, 2);
    // 换了大小：合成器还压着的留到它还。
    ring.resize(CONTENT.width + 8, CONTENT.height);
    let placement = Placement::Plain { origin: (0, 0) };
    let size = (CONTENT.width + 8, CONTENT.height);
    assert!(ring.begin(size, placement, |_| 9).expect("显卡好好的"));
    assert!(ring.fresh() && ring.has_old_sizes());
    ring.released(|_| true);
    let placement = Placement::Plain { origin: (0, 0) };
    assert!(ring.begin(size, placement, |_| 10).expect("显卡好好的"));
    assert!(!ring.has_old_sizes());
}

/// 显卡还在忙我们自己的别的活，还回来的图也接着画：刷新很快的屏幕上，画下一帧时上一帧常常还没画完。
#[test]
fn a_returned_image_is_painted_on_while_the_gpu_is_still_busy() {
    let Some(context) = context() else {
        return;
    };
    let Some(mut ring) = ring(&context) else {
        return;
    };
    let frame = frame();
    let mut buffers = 0;
    for step in 0..2 {
        draw(&mut ring, &frame, step, &mut buffers).expect("再建一张");
    }
    context.finish();
    let mut busy = GpuCanvas::new(Arc::clone(&context), 4096, 4096);
    whole(&mut busy, |painter| {
        for _ in 0..200 {
            painter.fill_rect(Rect::new(0, 0, 4096, 4096), Color::rgba(0.2, 0.4, 0.6, 0.1));
        }
    });
    context.renderer.lock().unwrap().flush();
    ring.released(|buffer| *buffer == 1);
    let (buffer, _) = draw(&mut ring, &frame, 2, &mut buffers).expect("还了一张");
    assert_eq!(buffer, 1);
    let pixels = ring.read_current();
    assert_close_sized(&expected(&frame, 2), &pixels, SURFACE.0, 2);
}

/// 另开一个设备，在只管计算的队列上填 `rounds` 遍 256 MB，不占画画的那条；返回填完时能读的文件描述符和收尾的。
/// 没有这种队列的显卡没有。
fn slow_reader(context: &GpuContext, rounds: usize) -> Option<(OwnedFd, impl FnOnce())> {
    let hal = unsafe { context.device.as_hal::<Vulkan>() }.expect("只建了 Vulkan 的实例");
    let instance = hal.shared_instance().raw_instance();
    let physical = hal.raw_physical_device();
    unsafe {
        let families = instance.get_physical_device_queue_family_properties(physical);
        let family = families.iter().position(|family| {
            family.queue_flags.contains(vk::QueueFlags::COMPUTE)
                && !family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
        })? as u32;
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&[1.0])];
        let extensions = [khr::external_semaphore_fd::NAME.as_ptr()];
        let info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .enabled_extension_names(&extensions);
        let device = instance.create_device(physical, &info, None).unwrap();
        let info = vk::BufferCreateInfo::default()
            .size(256 << 20)
            .usage(vk::BufferUsageFlags::TRANSFER_DST);
        let buffer = device.create_buffer(&info, None).unwrap();
        let needs = device.get_buffer_memory_requirements(buffer);
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(needs.memory_type_bits.trailing_zeros());
        let memory = device.allocate_memory(&info, None).unwrap();
        device.bind_buffer_memory(buffer, memory, 0).unwrap();
        let info = vk::CommandPoolCreateInfo::default().queue_family_index(family);
        let pool = device.create_command_pool(&info, None).unwrap();
        let info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .command_buffer_count(1);
        let commands = device.allocate_command_buffers(&info).unwrap();
        let begun = device.begin_command_buffer(commands[0], &Default::default());
        begun.unwrap();
        let after = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE);
        for round in 0..rounds {
            device.cmd_fill_buffer(commands[0], buffer, 0, vk::WHOLE_SIZE, round as u32);
            let copying = vk::PipelineStageFlags::TRANSFER;
            let flags = vk::DependencyFlags::empty();
            device.cmd_pipeline_barrier(commands[0], copying, copying, flags, &[after], &[], &[]);
        }
        device.end_command_buffer(commands[0]).unwrap();
        let handle = vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD;
        let mut exported = vk::ExportSemaphoreCreateInfo::default().handle_types(handle);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut exported);
        let filled = [device.create_semaphore(&info, None).unwrap()];
        let work = vk::SubmitInfo::default()
            .command_buffers(&commands)
            .signal_semaphores(&filled);
        let queue = device.get_device_queue(family, 0);
        device
            .queue_submit(queue, &[work], vk::Fence::null())
            .unwrap();
        let info = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(filled[0])
            .handle_type(handle);
        let export = khr::external_semaphore_fd::Device::new(instance, &device);
        let done = OwnedFd::from_raw_fd(export.get_semaphore_fd(&info).unwrap());
        Some((done, move || {
            device.device_wait_idle().unwrap();
            device.destroy_semaphore(filled[0], None);
            device.destroy_command_pool(pool, None);
            device.destroy_buffer(buffer, None);
            device.free_memory(memory, None);
            device.destroy_device(None);
        }))
    }
}

/// 合成器还了、它的显卡却还在读的，我们的显卡等它读完才往上画；程序自己不等。
#[test]
fn painting_waits_for_the_compositor_to_finish_reading() {
    let Some(context) = context() else {
        return;
    };
    let Some(mut ring) = ring(&context) else {
        return;
    };
    let frame = frame();
    let mut buffers = 0;
    for step in 0..2 {
        draw(&mut ring, &frame, step, &mut buffers).expect("再建一张");
    }
    context.finish();
    let Some((read, clean_up)) = slow_reader(&context, 60) else {
        return;
    };
    let is_read = || crate::sharing::is_ready(read.as_fd(), rustix::event::PollFlags::IN);
    ring.read_until(0, &read);
    ring.released(|buffer| *buffer == 1);
    let (buffer, _) = draw(&mut ring, &frame, 2, &mut buffers).expect("还了一张");
    assert_eq!(buffer, 1);
    assert!(!is_read(), "程序等了");
    context.finish();
    assert!(is_read(), "没等它读完就画了");
    clean_up();
}
