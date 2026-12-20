//! 预览里的图（原图、垫着的上一张、SVG 的整张渲染）画进 Tondo：状态机给的是 iced 的图片（解码进程交回的像素），
//! 第一次要画时在后台换成 Tondo 的（预乘、换字节顺序），换好交回界面线程。只留最近要画的那些：预览一次只看一张，
//! 加上换图时垫着的上一张、放大后读进来的块；原图按屏幕大小解，一张就是几十 MB，不能像缩略图那样攒着。
//!
//! 预览的模型里存 iced 的图是过渡：iced 删掉时模型直接存 Tondo 的图，这一层跟着删。

use std::cell::RefCell;

use bennu_ui_types::image::{Handle, Id};

use super::MainShell;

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

#[derive(Default)]
pub(super) struct PreviewPictures {
    /// 最近要画的在后面。
    pictures: RefCell<Vec<(Id, Picture)>>,
}

impl MainShell {
    /// 预览要画的这张图；还没换好时先没有，换好了界面会重画。缩略图缓存里的文件（预览先垫的缩略图）走缩略图那一份。
    pub(super) fn preview_picture(&self, handle: &Handle) -> Option<tondo::Image> {
        let (id, width, height, pixels) = match handle {
            Handle::Rgba {
                id,
                width,
                height,
                pixels,
            } => (id, width, height, pixels),
            Handle::Path(..) => return self.picture(handle),
            Handle::Bytes(..) => {
                unreachable!("预览的图都是解码进程交回的像素或缩略图文件，主程序不解编码好的字节")
            }
        };
        let mut pictures = self.preview_pictures.pictures.borrow_mut();
        if let Some(at) = pictures.iter().position(|(each, _)| each == id) {
            // 挪到最后：刚要画过。
            let entry = pictures.remove(at);
            let image = match &entry.1 {
                Picture::Ready(image) => Some(image.clone()),
                Picture::Converting(_) => None,
            };
            pictures.push(entry);
            return image;
        }
        pictures.push((*id, Picture::Converting(pixels.len())));
        let mut kept: usize = pictures.iter().map(|(_, picture)| picture.bytes()).sum();
        while pictures.len() > KEPT && kept > KEPT_BYTES {
            kept -= pictures.remove(0).1.bytes();
        }
        let (id, width, height, pixels) = (*id, *width, *height, pixels.clone());
        let handle = self.handle.clone().expect("画界面时框架已经开始跑了");
        self.executor.spawn_blocking(move || {
            let image = tondo::Image::from_rgba(width, height, pixels.to_vec())
                .expect("iced 的图是按宽高给的像素");
            handle.update(move |shell| shell.preview_pictures.converted(id, image));
        });
        None
    }
}

impl PreviewPictures {
    fn converted(&mut self, id: Id, image: tondo::Image) {
        // 换好以前已经被挤掉了（翻得快）：不留。
        if let Some((_, picture)) = self
            .pictures
            .get_mut()
            .iter_mut()
            .find(|(each, _)| *each == id)
        {
            *picture = Picture::Ready(image);
        }
    }
}
