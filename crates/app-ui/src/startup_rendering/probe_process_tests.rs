use super::*;

fn frame(pixel: [u8; 4], size: Size<u32>) -> Vec<u8> {
    pixel.repeat(size.width as usize * size.height as usize)
}

/// 整帧都是底色才算画出来了；差一个像素、全黑、尺寸对不上、空帧都不算。
#[test]
fn only_a_frame_of_the_background_color_counts() {
    let size = Size::new(4, 3);
    let background = canvas_bytes(PROBE_BACKGROUND);
    assert!(renders_background(&frame(background, size), size));

    let rounded = background.map(|channel| channel.saturating_add(PIXEL_TOLERANCE));
    assert!(renders_background(&frame(rounded, size), size));

    let mut one_wrong = frame(background, size);
    one_wrong[5 * 4 + 1] = 0;
    assert!(!renders_background(&one_wrong, size));

    assert!(!renders_background(&frame([0, 0, 0, 0], size), size));
    assert!(!renders_background(
        &frame(background, size),
        Size::new(4, 4)
    ));
    assert!(!renders_background(&[], Size::new(0, 0)));
}

/// 核对的字节和画布里真正存的排得一样：排错了，好好的显卡也当成画不出来，以后都不用它。
#[test]
fn the_background_is_checked_in_the_order_canvases_store_it() {
    let mut canvas = tondo::Canvas::new(PROBE_SIDE, PROBE_SIDE);
    let bounds = canvas.bounds();
    canvas.painter(bounds).fill_rect(bounds, PROBE_BACKGROUND);
    assert!(renders_background(
        canvas.pixels(),
        Size::new(PROBE_SIDE, PROBE_SIDE)
    ));
}

/// 同一台机器上驱动列出来的卡。
fn listed_cards(cards: &[(u32, u32, DeviceType)]) -> Vec<AdapterInfo> {
    cards
        .iter()
        .map(|&(vendor, device, device_type)| AdapterInfo {
            name: String::new(),
            vendor,
            device,
            device_type,
            driver: String::new(),
            driver_info: String::new(),
            backend: wgpu::Backend::Vulkan,
        })
        .collect()
}

#[test]
fn only_cpu_rasterizers_mean_software_rendering() {
    use DeviceType::{Cpu, IntegratedGpu, Other, VirtualGpu};
    let hardware = |device_types: &[DeviceType]| {
        let cards: Vec<_> = device_types.iter().map(|&kind| (0, 0, kind)).collect();
        any_hardware(&listed_cards(&cards))
    };
    assert!(!hardware(&[]));
    assert!(!hardware(&[Cpu, Cpu]));
    assert!(hardware(&[Cpu, IntegratedGpu]));
    assert!(hardware(&[Other])); // virgl：绘制在宿主显卡上
    assert!(hardware(&[VirtualGpu])); // venus
}

/// 多块卡里按厂商号、设备号认出画屏幕的那块，类型照驱动说的。
#[test]
fn takes_the_type_the_driver_reports_for_the_display_card() {
    use DeviceType::{Cpu, DiscreteGpu, IntegratedGpu};
    let adapters = listed_cards(&[
        (0x8086, 0x9a49, IntegratedGpu),
        (0x8086, 0x56a0, DiscreteGpu),
        (0x10005, 0x0000, Cpu),
    ]);
    for (vendor, device, expected) in [
        ("0x8086", "0x9a49", Some(IntegratedGpu)),
        ("0x8086", "0x56a0", Some(DiscreteGpu)),
        ("0x1234", "0x5678", None),
    ] {
        let gpu = DisplayRendererGpu::from_drm_ids(vendor, device);
        assert_eq!(
            type_of_the_display_card(&gpu, &adapters),
            expected,
            "{vendor}:{device}"
        );
    }
}
