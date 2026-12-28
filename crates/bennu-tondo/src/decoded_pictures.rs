//! 后台解好的像素，第一次要画时才去解。显示着的由画它的格子拿着，这里另外留着的按占的内存封顶、最久没画的先放手：
//! 滚过一个满是图片的大文件夹，内存不跟着涨；一屏的图比封顶还大（大屏、大图标）时照样都画得出，不会边扔边重解。

use std::collections::HashMap;
use std::hash::Hash;

use tondo::ImageWatch;

/// 留着等滚回来再画的最多占这么多内存（字节）。一张 128 见方的是 64 KiB，够一屏。
pub(crate) const BUDGET: usize = 8 << 20;

enum Picture {
    Decoding,
    Ready(Decoded),
    /// 解不了（文件坏了、没有）：不再试。原因解的时候记过日志。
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

/// 要画的那一张在哪一步。
pub(crate) enum Look {
    Ready(tondo::Image),
    Decoding,
    Unreadable,
    /// 头一回要，已经记成在解：调用方在后台解，解好交给 [`DecodedPictures::decoded`]。
    New,
}

/// `K` 认同一张图。
pub struct DecodedPictures<K> {
    pictures: HashMap<K, Picture>,
    /// 这里留着的一共多少字节。
    pub(crate) bytes: usize,
    clock: u64,
    /// 上次有格子来要图的钟点：这以后解好的还没轮到画，不能放手，不然白解。
    last_drawn: u64,
}

impl<K> Default for DecodedPictures<K> {
    fn default() -> Self {
        Self {
            pictures: HashMap::new(),
            bytes: 0,
            clock: 0,
            last_drawn: 0,
        }
    }
}

impl<K: Clone + Eq + Hash> DecodedPictures<K> {
    pub(crate) fn look(&mut self, key: K) -> Look {
        if let Some(image) = self.draw(&key) {
            return Look::Ready(image);
        }
        match self.pictures.get(&key) {
            Some(Picture::Decoding) => Look::Decoding,
            Some(Picture::Unreadable) => Look::Unreadable,
            Some(Picture::Ready(_)) | None => {
                self.pictures.insert(key, Picture::Decoding);
                Look::New
            }
        }
    }

    /// 解好了的拿来画；没有的不去解。
    pub(crate) fn draw(&mut self, key: &K) -> Option<tondo::Image> {
        self.clock += 1;
        self.last_drawn = self.clock;
        let Some(Picture::Ready(decoded)) = self.pictures.get_mut(key) else {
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

    pub(crate) fn drop_kept(&mut self, key: K) {
        if let Some(Picture::Ready(decoded)) = self.pictures.get_mut(&key) {
            self.bytes -= decoded.let_go();
        }
    }

    pub fn decoded(&mut self, key: K, image: Option<tondo::Image>) {
        let Some(image) = image else {
            self.pictures.insert(key, Picture::Unreadable);
            return;
        };
        self.clock += 1;
        self.bytes += bytes_of(&image);
        self.pictures.insert(
            key,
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
        self.pictures.retain(|key, picture| {
            let Picture::Ready(decoded) = picture else {
                return true;
            };
            if decoded.kept.is_some() && decoded.touched <= self.last_drawn {
                drawn.push((decoded.touched, key.clone()));
            }
            decoded.kept.is_some() || decoded.shown.is_alive()
        });
        drawn.sort_unstable_by_key(|(touched, _)| *touched);
        for (_, key) in drawn {
            if self.bytes <= BUDGET {
                break;
            }
            if let Some(Picture::Ready(decoded)) = self.pictures.get_mut(&key) {
                self.bytes -= decoded.let_go();
            }
        }
    }
}
