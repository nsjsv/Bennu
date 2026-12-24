//! 缩略图解成像素：缩略图缓存里做好了一张，第一次要画时由窗口在后台调 [`decode`]，解好交回 [`Thumbnails::decoded`]。
//! 显示着的由画它的格子拿着，这里另外留着的按占的内存封顶、最久没画的先放手：滚过一个满是图片的大文件夹，内存不跟着涨；
//! 一屏的缩略图比封顶还大（大屏、大图标）时照样都画得出，不会边扔边重解。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bennu_ui_types::image::{Handle, Id};
use tondo::ImageWatch;

/// 留着等滚回来再画的缩略图最多占这么多内存（字节）。一张 128 见方的是 64 KiB，够一屏。
const BUDGET: usize = 8 << 20;

enum Picture {
    Decoding,
    Ready(Decoded),
    /// 解不了（文件坏了、被删了）：不再试，格子里画类型图标。原因解的时候记过日志。
    Unreadable,
}

struct Decoded {
    /// 这里留着的那一份，放手以后没有。
    kept: Option<tondo::Image>,
    /// 放手以后还有格子画着的话，从这里再拿到。
    shown: ImageWatch,
    /// 上次画它（还没画过的是解好）时的钟点：超了预算先放手钟点最早的。
    touched: u64,
}

impl Decoded {
    fn image(&self) -> Option<tondo::Image> {
        self.kept.clone().or_else(|| self.shown.image())
    }

    /// 不再留着，返回留着时占的字节数。
    fn let_go(&mut self) -> usize {
        self.kept.take().as_ref().map_or(0, bytes_of)
    }
}

fn bytes_of(image: &tondo::Image) -> usize {
    image.premultiplied_pixels().len()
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
    /// 这里留着的一共多少字节。
    bytes: usize,
    clock: u64,
    /// 上次有格子来要图的钟点：这以后解好的还没轮到画，不能放手，不然白解。
    last_drawn: u64,
}

impl Thumbnails {
    pub fn lookup(&mut self, handle: &Handle) -> Lookup {
        let id = handle.id();
        if let Some(image) = self.draw(id) {
            return Lookup::Ready(image);
        }
        if let Some(Picture::Decoding | Picture::Unreadable) = self.pictures.get(&id) {
            return Lookup::NotYet;
        }
        self.pictures.insert(id, Picture::Decoding);
        Lookup::Decode {
            id,
            path: handle.path().to_path_buf(),
        }
    }

    /// 这张已经解好了就拿来画；没解的不去解（要的那一张还没好，先拿手上别的尺寸顶着）。
    pub fn at_hand(&mut self, handle: &Handle) -> Option<tondo::Image> {
        self.draw(handle.id())
    }

    /// 这张画上去就行，这里不用留：预览占位的大图一张几 MB，看完不会滚回来再要。
    pub fn let_go(&mut self, handle: &Handle) {
        if let Some(Picture::Ready(decoded)) = self.pictures.get_mut(&handle.id()) {
            self.bytes -= decoded.let_go();
        }
    }

    fn draw(&mut self, id: Id) -> Option<tondo::Image> {
        self.clock += 1;
        self.last_drawn = self.clock;
        let Some(Picture::Ready(decoded)) = self.pictures.get_mut(&id) else {
            return None;
        };
        let image = decoded.image()?;
        decoded.touched = self.clock;
        // 刚解好的一批就超了预算：画上去的由格子拿着，这里不用再留一份。
        if self.bytes > BUDGET {
            self.bytes -= decoded.let_go();
        }
        Some(image)
    }

    pub fn decoded(&mut self, id: Id, image: Option<tondo::Image>) {
        let Some(image) = image else {
            self.pictures.insert(id, Picture::Unreadable);
            return;
        };
        self.clock += 1;
        self.bytes += bytes_of(&image);
        self.pictures.insert(
            id,
            Picture::Ready(Decoded {
                shown: image.watch(),
                kept: Some(image),
                touched: self.clock,
            }),
        );
        if self.bytes > BUDGET {
            self.let_go_of_the_oldest();
        }
    }

    fn let_go_of_the_oldest(&mut self) {
        let mut drawn = Vec::new();
        self.pictures.retain(|id, picture| {
            let Picture::Ready(decoded) = picture else {
                return true;
            };
            if decoded.kept.is_some() && decoded.touched <= self.last_drawn {
                drawn.push((decoded.touched, *id));
            }
            decoded.kept.is_some() || decoded.shown.is_alive()
        });
        drawn.sort_unstable();
        for (_, id) in drawn {
            if self.bytes <= BUDGET {
                break;
            }
            if let Some(Picture::Ready(decoded)) = self.pictures.get_mut(&id) {
                self.bytes -= decoded.let_go();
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
