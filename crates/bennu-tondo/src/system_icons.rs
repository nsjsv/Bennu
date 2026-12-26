//! 系统图标主题里的文件图标：画到哪种才在后台去找、去解，每种解一次。图标文件可能是网上下来的主题带的，交给受限的
//! 解码进程解。没选「跟随系统」时这里什么都没有。

use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bennu_preview::system_icon::SystemIcon;
use desktop_linux::IconTheme;
use sandboxed_decoding::protocol::{DecodeBound, RasterSource};
use sandboxed_decoding::{BuiltinOutcome, DecoderPool, SourceFile};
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

/// 第几次换的主题里的哪个图标、哪一档。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct IconKey {
    round: u64,
    icon: SystemIcon,
    grade: Grade,
}

#[derive(Default)]
pub struct SystemIcons {
    /// 还没读到系统用哪个主题时没有。
    theme: Option<Arc<IconTheme>>,
    round: u64,
    known: RefCell<DecodedPictures<IconKey>>,
    fetcher: Option<Box<dyn Fn(WantedIcon) + Send>>,
}

/// 要去找、去解的一个图标。
struct WantedIcon {
    key: IconKey,
    theme: Arc<IconTheme>,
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
    /// 应用开始跑时调一次：以后在 `executor` 上找、解，好了经 `app` 交回 `icons` 指的这一份。
    pub fn fetch_on<A: 'static>(
        &mut self,
        executor: tokio::runtime::Handle,
        app: Handle<A>,
        icons: fn(&mut A) -> &mut Self,
    ) {
        self.fetcher = Some(Box::new(move |wanted| {
            let app = app.clone();
            executor.spawn(async move {
                let fetched = wanted.fetch().await;
                app.update(move |app| icons(app).accept(fetched));
            });
        }));
    }

    /// 系统现在用的主题；不跟随系统时没有。
    pub fn follow(&mut self, theme: Option<&Arc<IconTheme>>) {
        let same = self.theme.as_ref() == theme;
        // 内容一样也换上新读的那一份：同一份的下次比得出没换，不用整份比。
        self.theme = theme.cloned();
        if !same {
            self.round += 1;
            *self.known.get_mut() = DecodedPictures::default();
        }
    }

    /// 换主题以前要的不要了。
    fn accept(&mut self, fetched: FetchedIcon) {
        if fetched.key.round == self.round {
            self.known.get_mut().decoded(fetched.key, fetched.image);
        }
    }

    pub(crate) fn drawn<A: 'static>(
        &self,
        icon: SystemIcon,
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
    fn look(&self, icon: SystemIcon, grade: Grade) -> Look {
        let (Some(theme), Some(fetcher)) = (&self.theme, &self.fetcher) else {
            return Look::Decoding;
        };
        let key = |grade| IconKey {
            round: self.round,
            icon,
            grade,
        };
        let mut known = self.known.borrow_mut();
        let look = known.look(key(grade));
        if matches!(look, Look::New) {
            fetcher(WantedIcon {
                key: key(grade),
                theme: Arc::clone(theme),
            });
        }
        if matches!(look, Look::New | Look::Decoding) {
            let others = Grade::ALL.into_iter().rev();
            if let Some(picture) = others.map(key).find_map(|other| known.draw(other)) {
                return Look::Ready(picture);
            }
        }
        look
    }
}

impl WantedIcon {
    async fn fetch(self) -> FetchedIcon {
        let Self { key, theme } = self;
        let file = tokio::task::spawn_blocking(move || {
            let names = key.icon.names();
            let file = theme.file(&names, key.grade.size())?;
            // 像素图没法放大，直接找够大的；画的图多大都清楚，用专门给这个大小画的那张。
            match is_svg(&file) {
                true => Some(file),
                false => theme.file(&names, key.grade.pixels()),
            }
        })
        .await
        .expect("找文件不会 panic");
        let image = match file {
            Some(file) => decode_icon(&file, key.grade.pixels()).await,
            None => None,
        };
        FetchedIcon { key, image }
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
