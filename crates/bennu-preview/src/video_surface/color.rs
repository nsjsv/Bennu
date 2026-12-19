//! YUV 转 RGB、HDR 转普通亮度的参数：公式在 Tondo（`tondo::video`），iced 的着色器（`video.wgsl`）、Tondo 的着色器
//! 和 CPU 兜底都按它；改公式时三处一起改（删 iced 时这里的 `video.wgsl` 一起删）。
//!
//! HDR 的做法：PQ/HLG 先换成绝对亮度（尼特），BT.2020 原色换到 BT.709，再用 BT.2390
//! 的高光压缩把母带峰值压到普通视频的白（203 尼特，BT.2408）以内——暗部和中间调原样保留，
//! 只压亮部，最后按普通视频的 2.4 伽马编码。

use crate::video_preview::{VideoColor, VideoPrimaries, VideoTransfer, YuvMatrix};

#[cfg(test)]
pub(crate) use tondo::video::{
    compressed_nits, hlg_to_scene, nits_to_pq, pq_to_nits, HDR_SOURCE_PEAK_NITS, SDR_WHITE_NITS,
};
pub(crate) use tondo::video::{ColorParams, SampleDepth};

/// 按片源的矩阵、传输、原色算出换颜色的参数（公式本身在 Tondo 里，显卡、CPU 两路共用）。
pub(crate) fn color_params(color: VideoColor, depth: SampleDepth) -> ColorParams {
    let (kr, kb) = match color.matrix {
        YuvMatrix::Bt601 => (0.299, 0.114),
        YuvMatrix::Bt709 => (0.2126, 0.0722),
        YuvMatrix::Bt2020 => (0.2627, 0.0593),
    };
    let kg = 1.0 - kr - kb;
    let transfer = match color.transfer {
        VideoTransfer::Sdr => 0.0,
        VideoTransfer::Pq => 1.0,
        VideoTransfer::Hlg => 2.0,
    };
    let convert_gamut = match color.primaries {
        VideoPrimaries::Bt709 => 0.0,
        VideoPrimaries::Bt2020 => 1.0,
    };
    ColorParams {
        rows: [
            [1.0, 0.0, 2.0 * (1.0 - kr), 0.0],
            [
                1.0,
                -2.0 * kb * (1.0 - kb) / kg,
                -2.0 * kr * (1.0 - kr) / kg,
                0.0,
            ],
            [1.0, 2.0 * (1.0 - kb), 0.0, 0.0],
        ],
        modes: [depth.code_divisor(), transfer, convert_gamut, 0.0],
    }
}

#[cfg(test)]
#[path = "color_tests.rs"]
mod tests;
