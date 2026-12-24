//! 视频的一帧：ffmpeg 解出的 YUV 原样放着，颜色换算和缩放由画的时候做，CPU 不逐像素转。

use crate::picture::Picture;

mod color;

pub(crate) use color::{color_params, SampleDepth};

/// 一帧画面：ffmpeg nv12 / p010le 的原样字节，亮度层在前、色度交错层在后。界面直接画它（显卡上换颜色）。
#[derive(Debug)]
pub struct VideoPicture {
    frame: tondo::VideoFrame,
}

impl VideoPicture {
    pub(crate) fn new(frame: tondo::VideoFrame) -> Self {
        Self { frame }
    }

    /// 单独一帧，`bytes` 正好是 `width × height` 的一帧，宽高是偶数。
    #[cfg(test)]
    pub(crate) fn of_bytes(
        width: u32,
        height: u32,
        depth: SampleDepth,
        color: crate::video_preview::VideoColor,
        bytes: Vec<u8>,
    ) -> Self {
        let frame = tondo::VideoFrame::new(width, height, depth, color_params(color, depth), bytes);
        Self::new(frame.expect("偶数宽高、字节数对"))
    }

    pub(crate) fn width(&self) -> u32 {
        self.frame.width()
    }

    pub(crate) fn height(&self) -> u32 {
        self.frame.height()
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
    pub(crate) fn rgba_image(&self) -> Picture {
        Picture::Decoded(self.frame.scaled(self.width(), self.height()))
    }
}

#[cfg(test)]
#[path = "video_surface/tests.rs"]
mod tests;
