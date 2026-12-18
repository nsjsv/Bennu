//! 缩略图画进 Tondo 的格子：状态机说哪张做好了（文件在缩略图缓存里），第一次要画时在后台解成像素，解好交回
//! 界面线程。解好的按占的内存封顶，最久没画的先扔：滚过一个满是图片的大文件夹，内存不跟着涨。

use std::collections::HashMap;

use iced::advanced::image::{Handle, Id};

use super::MainShell;
use crate::thumbnail_cache::ThumbnailHandleEntry;

/// 解好的缩略图最多占这么多内存（字节）。列表里一张 128 见方的是 64 KiB，够一屏多的图标视图。
const BUDGET: usize = 24 << 20;

enum Picture {
    Decoding,
    Ready {
        image: tondo::Image,
        bytes: usize,
        /// 上次画它时的钟点：超了预算先扔钟点最早的。
        drawn: u64,
    },
    /// 解不了（文件坏了、被删了）：不再试，格子里画类型图标。
    Unreadable,
}

#[derive(Default)]
pub(super) struct Thumbnails {
    /// 按状态机的图片编号认：源文件换了内容，缓存文件原地重写，编号跟着换。
    pictures: HashMap<Id, Picture>,
    bytes: usize,
    clock: u64,
}

impl MainShell {
    /// 做好了的这张缩略图；还没解好时先没有，解好了界面会重画。
    pub(super) fn thumbnail(&self, ready: &ThumbnailHandleEntry) -> Option<tondo::Image> {
        self.picture(&ready.handle)
    }

    /// 缩略图缓存里的一张图（做好了的缩略图、工具栏按钮换上的图片）：第一次要画时在后台解，解好以前先没有。
    pub(super) fn picture(&self, handle: &Handle) -> Option<tondo::Image> {
        let mut thumbnails = self.thumbnails.borrow_mut();
        thumbnails.clock += 1;
        let clock = thumbnails.clock;
        let id = handle.id();
        match thumbnails.pictures.get_mut(&id) {
            Some(Picture::Ready { image, drawn, .. }) => {
                *drawn = clock;
                return Some(image.clone());
            }
            Some(Picture::Decoding | Picture::Unreadable) => return None,
            None => {}
        }
        let Handle::Path(_, path) = handle else {
            unreachable!("缩略图都是缓存目录里的文件")
        };
        thumbnails.pictures.insert(id, Picture::Decoding);
        let path = path.clone();
        let handle = self.handle.clone().expect("画界面时框架已经开始跑了");
        self.executor.spawn_blocking(move || {
            let image = decode(&path);
            handle.update(move |shell| shell.thumbnails.get_mut().decoded(id, image));
        });
        None
    }
}

impl Thumbnails {
    fn decoded(&mut self, id: Id, image: Option<tondo::Image>) {
        let Some(image) = image else {
            self.pictures.insert(id, Picture::Unreadable);
            return;
        };
        let bytes = image.width() as usize * image.height() as usize * 4;
        self.clock += 1;
        self.pictures.insert(
            id,
            Picture::Ready {
                image,
                bytes,
                drawn: self.clock,
            },
        );
        self.bytes += bytes;
        while self.bytes > BUDGET {
            let oldest = self
                .pictures
                .iter()
                .filter_map(|(id, picture)| match picture {
                    Picture::Ready { drawn, .. } => Some((*drawn, *id)),
                    Picture::Decoding | Picture::Unreadable => None,
                })
                .min()
                .map(|(_, id)| id)
                .expect("超了预算就至少有一张解好的");
            if let Some(Picture::Ready { bytes, .. }) = self.pictures.remove(&oldest) {
                self.bytes -= bytes;
            }
        }
    }
}

/// 缩略图缓存里的 PNG（规范格式，我们自己的缩略图进程写的，或者别的文件管理器按同一规范写的；iced 版也在
/// 进程里读它）。
#[allow(clippy::disallowed_methods, reason = "缩略图缓存里的 PNG，见上")]
fn decode(path: &std::path::Path) -> Option<tondo::Image> {
    let rgba = image::open(path).ok()?.to_rgba8();
    let (width, height) = rgba.dimensions();
    let image = tondo::Image::from_rgba(width, height, rgba.into_raw())
        .expect("像素数是照解出来的宽高给的");
    Some(image)
}
