use super::*;
use crate::video_preview::{VideoPrimaries, VideoTransfer, YuvMatrix};

const BT709_SDR: VideoColor = VideoColor {
    matrix: YuvMatrix::Bt709,
    transfer: VideoTransfer::Sdr,
    primaries: VideoPrimaries::Bt709,
};

#[test]
fn shader_parses_and_validates() {
    let module = naga::front::wgsl::parse_str(include_str!("video.wgsl"))
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(include_str!("video.wgsl"))));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap_or_else(|error| panic!("{error:?}"));
}

#[test]
fn software_fallback_converts_nv12_and_p010() {
    // 2×2 的白：亮度 235，色度中点 128。
    let mut nv12 = vec![235; 4];
    nv12.extend([128, 128]);
    let white = VideoPicture::new(2, 2, SampleDepth::Eight, BT709_SDR, nv12);
    assert_eq!(white.frame().rgba_bytes(), [255; 16]);

    // p010：10 位黑 64、色度中点 512，左移 6 位、小端。
    let sample = |value: u16| (value << 6).to_le_bytes();
    let mut p010 = Vec::new();
    for _ in 0..4 {
        p010.extend(sample(64));
    }
    p010.extend(sample(512));
    p010.extend(sample(512));
    let black = VideoPicture::new(2, 2, SampleDepth::Sixteen, BT709_SDR, p010);
    assert_eq!(
        black.frame().rgba_bytes(),
        [0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]
    );
}
