//! 系统图标主题里的图标（文件图标「跟随系统」时的、用户给文件夹、按钮、启动器选的）和用户选的图片：画到哪个才在后台
//! 去找、去解，每个解一次。图标文件可能是网上下来的主题带的，交给受限的解码进程解。都没有时这里什么都没有。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bennu_preview::system_icon::SystemIcon;
use desktop_linux::IconTheme;
use file_core::ChosenIcon;
use sandboxed_decoding::protocol::{DecodeBound, RasterSource};
use sandboxed_decoding::{BuiltinOutcome, DecoderPool, SourceFile};
use thumbnails::{
    load_or_generate_thumbnail, thumbnail_cache_dir, ThumbnailRequest, ThumbnailSourceMetadata,
};
use tondo_ui::{delayed, image, Element, Handle};

use crate::decoded_pictures::{DecodedPictures, Look};

/// 图标还没解好时，原来画的再留这么久；还是没有就先画顶替的。
pub(crate) const PATIENCE: Duration = Duration::from_secs(1);

/// 按画多大分几档：小的用主题专门画的小号，解出来的像素够 2 倍屏用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Grade {
    Row,
    Tile,
    LargeTile,
    Alone,
}

impl Grade {
    const ALL: [Self; 4] = [Self::Row, Self::Tile, Self::LargeTile, Self::Alone];

    fn of(side: f32) -> Self {
        match side {
            side if side <= 32.0 => Self::Row,
            side if side <= 64.0 => Self::Tile,
            side if side <= 128.0 => Self::LargeTile,
            _ => Self::Alone,
        }
    }

    /// 在主题里按多大找。
    fn size(self) -> u16 {
        match self {
            Self::Row => 24,
            Self::Tile => 48,
            Self::LargeTile => 96,
            Self::Alone => 256,
        }
    }

    fn pixels(self) -> u16 {
        match self {
            Self::Row => 64,
            Self::Tile => 128,
            Self::LargeTile => 256,
            Self::Alone => 512,
        }
    }
}

/// 要哪个图标。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Wanted {
    /// 主题里代表这种条目的。
    Kind(SystemIcon),
    /// 用户选的。
    Chosen(ChosenIcon),
}

/// 第几次换的主题里的哪个图标、哪一档。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct IconKey {
    round: u64,
    icon: Wanted,
    grade: Grade,
}

#[derive(Default)]
pub struct SystemIcons {
    /// 还没读到系统用哪个主题时没有。
    theme: Option<Arc<IconTheme>>,
    round: u64,
    /// 换了几次主题、解好了几张：没变，画出来的就还是那样。
    revision: u64,
    known: RefCell<DecodedPictures<IconKey>>,
    fetcher: Option<Box<dyn Fn(WantedIcon) + Send>>,
    /// 要画用户按名字选的图标、手上却没有主题：说一声，由应用去读。说过就不再说。
    ask_for_theme: Option<Box<dyn Fn() + Send>>,
    asked_for_theme: Cell<bool>,
}

/// 要去找、去解的一个图标。
struct WantedIcon {
    key: IconKey,
    place: Place,
}

/// 去哪儿找。
enum Place {
    Kind(Arc<IconTheme>, SystemIcon),
    Named(Arc<IconTheme>, Arc<str>),
    File(PathBuf),
}

/// 找来的；主题里没有、解不了的没有图。
struct FetchedIcon {
    key: IconKey,
    image: Option<tondo::Image>,
}

/// 这会儿画的是什么。换了一样就是换了图，新旧慢慢换过去。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SystemIconShown {
    /// 还没解好。
    Awaiting,
    /// 第几次换的主题里的。
    Themed(u64),
    /// 那个主题里没有，画的是顶替的。
    Replaced(u64),
}

impl SystemIcons {
    /// 应用开始跑时调一次：以后在 `executor` 上找、解，好了经 `app` 交回 `icons` 指的这一份。`want_theme` 是没选
    /// 「跟随系统」也要用到主题时叫的，应用读好了照旧经 [`Self::follow`] 交来。
    pub fn fetch_on<A: 'static>(
        &mut self,
        executor: tokio::runtime::Handle,
        app: Handle<A>,
        icons: fn(&mut A) -> &mut Self,
        want_theme: fn(&mut A),
    ) {
        let asked = app.clone();
        self.ask_for_theme = Some(Box::new(move || asked.update(want_theme)));
        self.fetcher = Some(Box::new(move |wanted| {
            let app = app.clone();
            executor.spawn(async move {
                let fetched = wanted.fetch().await;
                app.update(move |app| icons(app).accept(fetched));
            });
        }));
    }

    /// 系统现在用的主题；用不着时没有。
    pub fn follow(&mut self, theme: Option<&Arc<IconTheme>>) {
        let same = self.theme.as_ref() == theme;
        // 内容一样也换上新读的那一份：同一份的下次比得出没换，不用整份比。
        self.theme = theme.cloned();
        if !same {
            self.round += 1;
            self.revision += 1;
            *self.known.get_mut() = DecodedPictures::default();
        }
    }

    /// 换主题以前要的不要了。
    fn accept(&mut self, fetched: FetchedIcon) {
        if fetched.key.round == self.round {
            self.revision += 1;
            self.known.get_mut().decoded(fetched.key, fetched.image);
        }
    }

    /// 没变的话，同一个图标画出来还是那样。
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 主题里代表这种条目的图标，`side` 见方；没有的画 `instead`。
    pub(crate) fn drawn<A: 'static>(
        &self,
        icon: SystemIcon,
        side: f32,
        instead: impl FnOnce() -> Element<A>,
    ) -> (Element<A>, SystemIconShown) {
        self.picture(Wanted::Kind(icon), side, instead)
    }

    /// 用户选的图标，`side` 见方；找不到（主题卸了、图片删了）、解不了的画 `instead`。
    pub(crate) fn chosen<A: 'static>(
        &self,
        icon: &ChosenIcon,
        side: f32,
        instead: impl FnOnce() -> Element<A>,
    ) -> (Element<A>, SystemIconShown) {
        self.picture(Wanted::Chosen(icon.clone()), side, instead)
    }

    fn picture<A: 'static>(
        &self,
        icon: Wanted,
        side: f32,
        instead: impl FnOnce() -> Element<A>,
    ) -> (Element<A>, SystemIconShown) {
        match self.look(icon, Grade::of(side)) {
            Look::Ready(picture) => (
                image(picture).width(side).height(side).into(),
                SystemIconShown::Themed(self.round),
            ),
            Look::Unreadable => (instead(), SystemIconShown::Replaced(self.round)),
            Look::Decoding | Look::New => (
                delayed(instead(), PATIENCE).into(),
                SystemIconShown::Awaiting,
            ),
        }
    }

    /// 要的那一档没好时，手上有别的档先用它，不空着。
    fn look(&self, icon: Wanted, grade: Grade) -> Look {
        let Some(fetcher) = &self.fetcher else {
            return Look::Decoding;
        };
        let Some(place) = self.place(&icon) else {
            return Look::Decoding;
        };
        let key = |grade| IconKey {
            round: self.round,
            icon: icon.clone(),
            grade,
        };
        let mut known = self.known.borrow_mut();
        let look = known.look(key(grade));
        if matches!(look, Look::New) {
            fetcher(WantedIcon {
                key: key(grade),
                place,
            });
        }
        if matches!(look, Look::New | Look::Decoding) {
            let others = Grade::ALL.into_iter().rev();
            if let Some(picture) = others.map(key).find_map(|other| known.draw(&other)) {
                return Look::Ready(picture);
            }
        }
        look
    }

    /// 要用主题、主题还没读到时没有；没人在读的叫应用去读。
    fn place(&self, icon: &Wanted) -> Option<Place> {
        let theme = self.theme.as_ref().map(Arc::clone);
        match icon {
            Wanted::Kind(icon) => Some(Place::Kind(theme?, *icon)),
            Wanted::Chosen(ChosenIcon::Picture(file)) => Some(Place::File(file.clone())),
            Wanted::Chosen(ChosenIcon::Themed(name)) => {
                if theme.is_none() {
                    self.ask_for_theme();
                }
                Some(Place::Named(theme?, Arc::clone(name)))
            }
        }
    }

    fn ask_for_theme(&self) {
        if let (Some(ask), false) = (&self.ask_for_theme, self.asked_for_theme.replace(true)) {
            ask();
        }
    }
}

impl WantedIcon {
    async fn fetch(self) -> FetchedIcon {
        let Self { key, place } = self;
        let grade = key.grade;
        let image = match place {
            Place::Kind(theme, icon) => {
                let names = icon.names();
                themed_image(grade, move |size| theme.file(&names, size)).await
            }
            Place::Named(theme, name) => {
                themed_image(grade, move |size| theme.application_file(&name, size)).await
            }
            Place::File(file) => chosen_picture(&file, grade.pixels()).await,
        };
        FetchedIcon { key, image }
    }
}

async fn themed_image(
    grade: Grade,
    find: impl Fn(u16) -> Option<PathBuf> + Send + 'static,
) -> Option<tondo::Image> {
    let file = tokio::task::spawn_blocking(move || fitting(grade, find))
        .await
        .expect("找文件不会 panic")?;
    decode_icon(&file, grade.pixels()).await
}

/// 用户选的图片，最长边不小于 `pixels`（本来就小的照原样）。可能是一张大照片，走缩略图那一套：什么格式都认，做过一次
/// 就存在缓存里，下次开程序不用再解原图。读不了的没有图，原因记进日志。
pub async fn chosen_picture(file: &Path, pixels: u16) -> Option<tondo::Image> {
    let made = async {
        let metadata = tokio::fs::metadata(file)
            .await
            .map_err(|error| error.to_string())?;
        let version = ThumbnailSourceMetadata {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        };
        let request = ThumbnailRequest::new(file, version, pixels.into());
        load_or_generate_thumbnail(thumbnail_cache_dir(), request)
            .await
            .map_err(|error| error.to_string())
    };
    match made.await {
        Ok(thumbnail) => {
            tokio::task::spawn_blocking(move || crate::thumbnails::decode(&thumbnail.output))
                .await
                .expect("解缓存里的图不会 panic")
        }
        Err(reason) => {
            tracing::warn!(file = %file.display(), reason, "a chosen picture could not be read");
            None
        }
    }
}

/// 像素图没法放大，直接找够大的；画的图多大都清楚，用专门给这个大小画的那张。
fn fitting(grade: Grade, find: impl Fn(u16) -> Option<PathBuf>) -> Option<PathBuf> {
    let file = find(grade.size())?;
    match is_svg(&file) {
        true => Some(file),
        false => find(grade.pixels()),
    }
}

fn is_svg(file: &Path) -> bool {
    file.extension()
        .is_some_and(|extension| extension == "svg" || extension == "svgz")
}

/// 图标文件解成最长边 `pixels`。可能是别的程序、别人做的主题装进来的，所以交给受限的解码进程。解不了的（坏文件、XPM 这类
/// 内置解码器不认的）没有图，由画的地方换成通用的，原因记进日志。
pub async fn decode_icon(file: &Path, pixels: u16) -> Option<tondo::Image> {
    let decoded = match decoded_pixels(file, pixels).await {
        Ok(decoded) => decoded,
        Err(reason) => {
            tracing::warn!(file = %file.display(), reason, "an icon could not be decoded");
            return None;
        }
    };
    let (width, height) = (decoded.width(), decoded.height());
    let image = tondo::Image::from_rgba(width, height, decoded.into_bytes().into());
    Some(image.expect("像素是照这个宽高解出来的"))
}

async fn decoded_pixels(
    file: &Path,
    pixels: u16,
) -> Result<sandboxed_decoding::RgbaPixels, String> {
    let pool = DecoderPool::shared();
    let source = SourceFile::open(file).map_err(|error| error.to_string())?;
    if is_svg(file) {
        let drawn = pool.svg_thumbnail(&source, pixels.into()).await;
        return drawn.map_err(|error| error.to_string());
    }
    let bound = DecodeBound::within(pixels.into(), pixels.into());
    match pool
        .decode_image(&source, RasterSource::Picture, bound)
        .await
        .map_err(|error| error.to_string())?
    {
        BuiltinOutcome::Done(decoded) => Ok(decoded.pixels),
        BuiltinOutcome::NeedsFfmpeg { .. } => Err("not a format icons come in".to_owned()),
    }
}

#[cfg(test)]
#[path = "system_icons_tests.rs"]
mod tests;
