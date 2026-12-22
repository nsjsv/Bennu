//! 视频的一帧：ffmpeg 解出的 YUV 原样放着，颜色换算和缩放由画的时候做，CPU 不逐像素转。

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use bennu_ui_types::image;

use crate::video_preview::VideoColor;

mod color;

use color::color_params;
pub(crate) use color::SampleDepth;

static NEXT_PICTURE_ID: AtomicU64 = AtomicU64::new(1);

/// 一帧画面：ffmpeg nv12 / p010le 的原样字节，亮度层在前、色度交错层在后。宽高是偶数。字节放在
/// [`tondo::VideoFrame`] 里，界面直接画它（显卡上换颜色）。
pub struct VideoPicture {
    id: u64,
    frame: tondo::VideoFrame,
}

impl VideoPicture {
    /// `width`、`height` 是偶数，`bytes` 正好是一帧（[`picture_bytes`]）：出帧的设置（`FramePlan`）保证这两样。
    pub(crate) fn new(
        width: u32,
        height: u32,
        depth: SampleDepth,
        color: VideoColor,
        bytes: Vec<u8>,
    ) -> Self {
        let frame = tondo::VideoFrame::new(width, height, depth, color_params(color, depth), bytes)
            .expect("出帧的设置保证偶数宽高、一帧正好这么多字节");
        Self {
            id: NEXT_PICTURE_ID.fetch_add(1, Ordering::Relaxed),
            frame,
        }
    }

    pub(crate) fn width(&self) -> u32 {
        self.frame.width()
    }

    pub(crate) fn height(&self) -> u32 {
        self.frame.height()
    }

    fn depth(&self) -> SampleDepth {
        self.frame.depth()
    }

    /// 画这一帧用的。
    pub(crate) fn frame(&self) -> &tondo::VideoFrame {
        &self.frame
    }

    #[cfg(test)]
    pub(crate) fn same_pixels(&self, other: &VideoPicture) -> bool {
        self.frame.luma_bytes() == other.frame.luma_bytes()
            && self.frame.chroma_bytes() == other.frame.chroma_bytes()
    }

    /// 在 CPU 上按同一套公式换成 RGBA：颜色（含 HDR 压缩）和显卡画出来的一样。
    pub(crate) fn rgba_image(&self) -> image::Handle {
        image::Handle::from_rgba(self.width(), self.height(), self.frame.rgba_bytes())
    }
}

impl fmt::Debug for VideoPicture {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VideoPicture")
            .field("id", &self.id)
            .field("width", &self.width())
            .field("height", &self.height())
            .field("depth", &self.depth())
            .finish()
    }
}

/// 一帧 4:2:0 画面的字节数。
pub(crate) fn picture_bytes(width: u32, height: u32, depth: SampleDepth) -> usize {
    width as usize * height as usize * 3 / 2 * depth.bytes()
}

#[cfg(test)]
#[path = "video_surface/tests.rs"]
mod tests;
