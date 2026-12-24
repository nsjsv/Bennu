//! 预览里的一张图。解码进程交回的像素在后台就做成能直接画的样子，状态机拿着的和界面画的是同一份：换了文件、关了预览，
//! 状态机一放手内存就还回去，界面那边不另存。

use bennu_ui_types::image::Handle;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// 缩略图缓存里的文件（原图解好以前先垫着）：宿主有解好的那一份，和文件列表共用。
    Thumbnail(Handle),
    /// 解好的。
    Decoded(tondo::Image),
}

impl Picture {
    /// 直通透明度的 RGBA。换一遍像素要时间，大图在后台调。
    pub fn from_rgba(width: u32, height: u32, pixels: impl Into<Vec<u8>>) -> Self {
        let image = tondo::Image::from_rgba(width, height, pixels.into())
            .expect("像素是照这个宽高解出来的");
        Self::Decoded(image)
    }
}

/// 解好的那张有多少像素。
#[cfg(test)]
pub(crate) fn pixel_size(picture: &Picture) -> (u32, u32) {
    match picture {
        Picture::Decoded(image) => (image.width(), image.height()),
        Picture::Thumbnail(_) => panic!("是缩略图文件，还没解"),
    }
}
