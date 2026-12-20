//! 预览里的图（原图、垫着的上一张、SVG 的整张渲染）画进 Tondo：预览状态机给的是 iced 的图片（解码进程交回的像素），
//! 第一次要画时由窗口在后台换成 Tondo 的（[`convert`]：预乘、换字节顺序），换好交回 [`PreviewPictures::converted`]。
//! 只留最近要画的那些：预览一次只看一张，加上换图时垫着的上一张、放大后读进来的块；原图按屏幕大小解，一张就是几十
//! MB，不能像缩略图那样攒着。
//!
//! 预览的模型里存 iced 的图是过渡：iced 删掉时模型直接存 Tondo 的图，这一层跟着删。

use bennu_ui_types::image::{Handle, Id};
use bennu_ui_types::image::Bytes;

/// 至少留几张：正在看的、垫着的上一张、各自的占位小图。
const KEPT: usize = 4;
/// 超过这几张以后，一共留多少字节：放大后看得见的块（2000×1200 的窗口 1:1 约 54 块 × 256 KB）都留得下。
const KEPT_BYTES: usize = 192 << 20;

enum Picture {
    /// 在换，换好多少字节。
    Converting(usize),
    Ready(tondo::Image),
}

impl Picture {
    fn bytes(&self) -> usize {
        match self {
            Picture::Converting(bytes) => *bytes,
            Picture::Ready(image) => image.premultiplied_pixels().len(),
        }
    }
}

/// 要画一张预览的图时它在哪一步。
pub enum PreviewLookup {
    Ready(tondo::Image),
    /// 在换：这次先不画。
    NotYet,
    /// 缩略图缓存里的文件（预览先垫的缩略图）：走窗口的缩略图那一份（`crate::Thumbnails`）。
    Thumbnail,
    /// 头一回要：调用方在后台 [`convert`]，换好交给 [`PreviewPictures::converted`]。
    Convert {
        id: Id,
        width: u32,
        height: u32,
        pixels: Bytes,
    },
}

#[derive(Default)]
pub struct PreviewPictures {
    /// 最近要画的在后面。
    pictures: Vec<(Id, Picture)>,
}

impl PreviewPictures {
    pub fn lookup(&mut self, handle: &Handle) -> PreviewLookup {
        let (id, width, height, pixels) = match handle {
            Handle::Rgba {
                id,
                width,
                height,
                pixels,
            } => (id, width, height, pixels),
            Handle::Path(..) => return PreviewLookup::Thumbnail,
            Handle::Bytes(..) => {
                unreachable!("预览的图都是解码进程交回的像素或缩略图文件，窗口不解编码好的字节")
            }
        };
        if let Some(at) = self.pictures.iter().position(|(each, _)| each == id) {
            // 挪到最后：刚要画过。
            let entry = self.pictures.remove(at);
            let lookup = match &entry.1 {
                Picture::Ready(image) => PreviewLookup::Ready(image.clone()),
                Picture::Converting(_) => PreviewLookup::NotYet,
            };
            self.pictures.push(entry);
            return lookup;
        }
        self.pictures.push((*id, Picture::Converting(pixels.len())));
        let mut kept: usize = self
            .pictures
            .iter()
            .map(|(_, picture)| picture.bytes())
            .sum();
        while self.pictures.len() > KEPT && kept > KEPT_BYTES {
            kept -= self.pictures.remove(0).1.bytes();
        }
        PreviewLookup::Convert {
            id: *id,
            width: *width,
            height: *height,
            pixels: pixels.clone(),
        }
    }

    pub fn converted(&mut self, id: Id, image: tondo::Image) {
        // 换好以前已经被挤掉了（翻得快）：不留。
        if let Some((_, picture)) = self.pictures.iter_mut().find(|(each, _)| *each == id) {
            *picture = Picture::Ready(image);
        }
    }
}

/// iced 的像素换成 Tondo 的图（后台做：一张原图几十 MB）。
pub fn convert(width: u32, height: u32, pixels: &Bytes) -> tondo::Image {
    tondo::Image::from_rgba(width, height, pixels.to_vec()).expect("iced 的图是按宽高给的像素")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(side: u32) -> Handle {
        Handle::from_rgba(side, side, vec![255; (side * side * 4) as usize])
    }

    #[test]
    fn a_picture_is_converted_once_and_the_oldest_go_over_the_budget() {
        let mut pictures = PreviewPictures::default();
        // 一张 4096 见方 = 64 MiB：四张以上、超过 192 MiB 时最早的扔掉。
        let handles: Vec<Handle> = (0..5).map(|_| picture(4096)).collect();
        for handle in &handles {
            let PreviewLookup::Convert {
                id,
                width,
                height,
                pixels,
            } = pictures.lookup(handle)
            else {
                panic!("头一回要的得去换");
            };
            assert!(matches!(pictures.lookup(handle), PreviewLookup::NotYet));
            pictures.converted(id, convert(width, height, &pixels));
        }
        assert!(matches!(
            pictures.lookup(&handles[4]),
            PreviewLookup::Ready(_)
        ));
        assert!(
            matches!(pictures.lookup(&handles[0]), PreviewLookup::Convert { .. }),
            "最早的那张被扔了"
        );
    }
}
