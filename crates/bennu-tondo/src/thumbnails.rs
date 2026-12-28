//! 缩略图解成像素：缩略图缓存里做好了一张，第一次要画时由窗口在后台调 [`decode`]，解好交回
//! [`DecodedPictures::decoded`]。留多少见那里。

use std::path::{Path, PathBuf};

use bennu_ui_types::image::{Handle, Id};

use crate::decoded_pictures::{DecodedPictures, Look};

/// 按缩略图的图片编号认：源文件换了内容，缓存文件原地重写，编号跟着换（`CachedThumbnail::image_handle`）。
pub type Thumbnails = DecodedPictures<Id>;

/// 要画一张缩略图时它在哪一步。
pub enum Lookup {
    Ready(tondo::Image),
    /// 在解，或者解不了：这次先画类型图标。
    NotYet,
    /// 头一回要：调用方在后台 [`decode`] 这个文件，解好交给 [`DecodedPictures::decoded`]。
    Decode {
        id: Id,
        path: PathBuf,
    },
}

impl Thumbnails {
    pub fn lookup(&mut self, handle: &Handle) -> Lookup {
        let id = handle.id();
        match self.look(id) {
            Look::Ready(image) => Lookup::Ready(image),
            Look::Decoding | Look::Unreadable => Lookup::NotYet,
            Look::New => Lookup::Decode {
                id,
                path: handle.path().to_path_buf(),
            },
        }
    }

    /// 这张已经解好了就拿来画；没解的不去解（要的那一张还没好，先拿手上别的尺寸顶着）。
    pub fn at_hand(&mut self, handle: &Handle) -> Option<tondo::Image> {
        self.draw(&handle.id())
    }

    /// 这张画上去就行，这里不用留：预览占位的大图一张几 MB，看完不会滚回来再要。
    pub fn let_go(&mut self, handle: &Handle) {
        self.drop_kept(handle.id());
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
    use tondo::ImageWatch;

    use super::*;
    use crate::decoded_pictures::BUDGET;

    fn picture_at(path: &str) -> Handle {
        Handle::new(path, PathBuf::from(path))
    }

    /// 1024 见方，4 MiB：两张就到顶。
    fn large_picture() -> Option<tondo::Image> {
        let side = 1024;
        Some(
            tondo::Image::from_rgba(side, side, vec![0; (side * side * 4) as usize])
                .expect("像素数对"),
        )
    }

    fn handles(count: usize) -> Vec<Handle> {
        (0..count)
            .map(|index| picture_at(&format!("/nowhere/{index}.png")))
            .collect()
    }

    fn asked_to_decode(thumbnails: &mut Thumbnails, handle: &Handle) -> Id {
        match thumbnails.lookup(handle) {
            Lookup::Decode { id, .. } => id,
            Lookup::Ready(_) | Lookup::NotYet => panic!("手上没有的得去解"),
        }
    }

    #[test]
    fn a_picture_is_decoded_once_and_dropped_oldest_first_over_the_budget() {
        let mut thumbnails = Thumbnails::default();
        let handles = handles(4);
        for handle in &handles {
            let id = asked_to_decode(&mut thumbnails, handle);
            assert!(
                matches!(thumbnails.lookup(handle), Lookup::NotYet),
                "解着时不再要"
            );
            thumbnails.decoded(id, large_picture());
        }
        assert!(thumbnails.bytes <= BUDGET);
        assert!(matches!(thumbnails.lookup(&handles[3]), Lookup::Ready(_)));
        assert!(thumbnails.at_hand(&handles[3]).is_some());
        asked_to_decode(&mut thumbnails, &handles[0]);
        assert!(
            thumbnails.at_hand(&handles[0]).is_none(),
            "还在解的不算手上有"
        );
    }

    /// 一屏的缩略图比预算大：一批解好的都画得上，画着的一直拿得到，不去重解；不画了就不占着。
    #[test]
    fn a_screenful_larger_than_the_budget_is_decoded_once() {
        let mut thumbnails = Thumbnails::default();
        let handles = handles(6);
        let asked: Vec<Id> = handles
            .iter()
            .map(|handle| asked_to_decode(&mut thumbnails, handle))
            .collect();
        for id in asked {
            thumbnails.decoded(id, large_picture());
        }
        let mut shown = Vec::new();
        for _ in 0..2 {
            shown = handles
                .iter()
                .map(|handle| match thumbnails.lookup(handle) {
                    Lookup::Ready(image) => image,
                    Lookup::NotYet | Lookup::Decode { .. } => panic!("画着的不用再解"),
                })
                .collect();
        }
        assert!(thumbnails.bytes <= BUDGET);
        let watches: Vec<ImageWatch> = shown.iter().map(tondo::Image::watch).collect();
        drop(shown);
        let left = watches.iter().filter(|watch| watch.is_alive()).count();
        assert_eq!(left * 4 * 1024 * 1024, thumbnails.bytes);
    }

    #[test]
    fn a_picture_let_go_is_still_at_hand_while_it_is_shown() {
        let mut thumbnails = Thumbnails::default();
        let handle = picture_at("/nowhere/placeholder.png");
        let id = asked_to_decode(&mut thumbnails, &handle);
        thumbnails.decoded(id, large_picture());
        let shown = thumbnails.at_hand(&handle);
        thumbnails.let_go(&handle);
        assert_eq!(thumbnails.bytes, 0);
        assert!(thumbnails.at_hand(&handle).is_some());
        drop(shown);
        asked_to_decode(&mut thumbnails, &handle);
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
