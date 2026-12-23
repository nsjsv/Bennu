//! 缩略图解成像素：缩略图缓存里做好了一张，第一次要画时由窗口在后台调 [`decode`]，解好交回 [`Thumbnails::decoded`]。
//! 解好的按占的内存封顶，最久没画的先扔：滚过一个满是图片的大文件夹，内存不跟着涨。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bennu_ui_types::image::{Handle, Id};

/// 解好的缩略图最多占这么多内存（字节）。一张 128 见方的是 64 KiB，够一屏多的图标视图。
const BUDGET: usize = 24 << 20;

enum Picture {
    Decoding,
    Ready {
        image: tondo::Image,
        bytes: usize,
        /// 上次画它时的钟点：超了预算先扔钟点最早的。
        drawn: u64,
    },
    /// 解不了（文件坏了、被删了）：不再试，格子里画类型图标。原因解的时候记过日志。
    Unreadable,
}

/// 要画一张缩略图时它在哪一步。
pub enum Lookup {
    Ready(tondo::Image),
    /// 在解，或者解不了：这次先画类型图标。
    NotYet,
    /// 头一回要：调用方在后台 [`decode`] 这个文件，解好交给 [`Thumbnails::decoded`]。
    Decode {
        id: Id,
        path: PathBuf,
    },
}

#[derive(Default)]
pub struct Thumbnails {
    /// 按缩略图的图片编号认：源文件换了内容，缓存文件原地重写，编号跟着换（`CachedThumbnail::image_handle`）。
    pictures: HashMap<Id, Picture>,
    bytes: usize,
    clock: u64,
}

impl Thumbnails {
    pub fn lookup(&mut self, handle: &Handle) -> Lookup {
        self.clock += 1;
        let clock = self.clock;
        let id = handle.id();
        match self.pictures.get_mut(&id) {
            Some(Picture::Ready { image, drawn, .. }) => {
                *drawn = clock;
                return Lookup::Ready(image.clone());
            }
            Some(Picture::Decoding | Picture::Unreadable) => return Lookup::NotYet,
            None => {}
        }
        let Handle::Path(_, path) = handle else {
            unreachable!("缩略图都是缓存目录里的文件")
        };
        self.pictures.insert(id, Picture::Decoding);
        Lookup::Decode {
            id,
            path: path.clone(),
        }
    }

    /// 这张已经解好了就拿来画；没解的不去解（要的那一张还没好，先拿手上别的尺寸顶着）。
    pub fn at_hand(&mut self, handle: &Handle) -> Option<tondo::Image> {
        self.clock += 1;
        match self.pictures.get_mut(&handle.id())? {
            Picture::Ready { image, drawn, .. } => {
                *drawn = self.clock;
                Some(image.clone())
            }
            Picture::Decoding | Picture::Unreadable => None,
        }
    }

    pub fn decoded(&mut self, id: Id, image: Option<tondo::Image>) {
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

/// 解缩略图缓存里的 PNG（规范格式，我们自己的缩略图进程写的，或者别的文件管理器按同一规范写的）。
/// 解不了时记一条警告，返回 `None`：调用方画类型图标，不再试这一张。
#[allow(clippy::disallowed_methods, reason = "缩略图缓存里的 PNG，见上")]
pub fn decode(path: &Path) -> Option<tondo::Image> {
    let rgba = match image::open(path) {
        Ok(decoded) => decoded.to_rgba8(),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "缩略图缓存里的图解不了，这一张画类型图标");
            return None;
        }
    };
    let (width, height) = rgba.dimensions();
    let image = tondo::Image::from_rgba(width, height, rgba.into_raw())
        .expect("像素数是照解出来的宽高给的");
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试里的缩略图：只要编号和路径（门户、主窗口里由 `CachedThumbnail::image_handle` 给）。
    #[allow(
        clippy::disallowed_methods,
        reason = "只借它由路径算编号，读文件走的是上面的 decode"
    )]
    fn picture_at(path: &str) -> Handle {
        Handle::from_path(path)
    }

    #[test]
    fn a_picture_is_decoded_once_and_dropped_oldest_first_over_the_budget() {
        let mut thumbnails = Thumbnails::default();
        let handle = |name: &str| picture_at(&format!("/nowhere/{name}.png"));
        // 一张 1024 见方 = 4 MiB，七张超过 24 MiB。
        let side = 1024;
        let picture = || tondo::Image::from_rgba(side, side, vec![0; (side * side * 4) as usize]);
        for index in 0..7 {
            let handle = handle(&index.to_string());
            let Lookup::Decode { id, .. } = thumbnails.lookup(&handle) else {
                panic!("头一回要的得去解");
            };
            assert!(
                matches!(thumbnails.lookup(&handle), Lookup::NotYet),
                "解着时不再要"
            );
            thumbnails.decoded(id, Some(picture().expect("像素数对")));
        }
        assert!(thumbnails.bytes <= BUDGET);
        assert!(
            matches!(thumbnails.lookup(&handle("0")), Lookup::Decode { .. }),
            "最早的那张被扔了，要了再解"
        );
        assert!(matches!(thumbnails.lookup(&handle("6")), Lookup::Ready(_)));
        assert!(thumbnails.at_hand(&handle("6")).is_some());
        assert!(
            thumbnails.at_hand(&handle("0")).is_none(),
            "还在解的不算手上有"
        );
    }

    #[test]
    fn a_picture_that_cannot_be_read_is_not_tried_again() {
        let mut thumbnails = Thumbnails::default();
        let handle = picture_at("/nowhere/broken.png");
        let Lookup::Decode { id, path } = thumbnails.lookup(&handle) else {
            panic!("头一回要的得去解");
        };
        thumbnails.decoded(id, decode(&path));
        assert!(matches!(thumbnails.lookup(&handle), Lookup::NotYet));
    }
}
