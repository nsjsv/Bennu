//! 文章（Markdown）里的图从哪来：界面排到了哪张（[`Pictures`]）就在后台去拿、解好交回。本机的按文章所在的文件夹找；网上的
//! 只在读的人点过以后才会来要，在这里下载。解码都在受限的解码进程里。

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bennu_localization::{format_file_size, tr};
use file_core::ImageKind;
use futures::{Stream, StreamExt};
use sandboxed_decoding::protocol::{DecodeBound, RasterSource};
use sandboxed_decoding::{BuiltinOutcome, DecoderPool, SourceFile};
use tondo_ui::markdown::{on_the_web, PictureAnswer, PictureWanted};
use url::Url;

use crate::original_image_preview::ORIGINAL_IMAGE_DECODE_SEMAPHORE;

/// 一起去拿几张：网站慢的时候别的还接着来。解码另外排队，一次一张。
const AT_ONCE: usize = 16;
const DOWNLOAD_LIMIT_BYTES: u64 = 20 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 多久一个字节都没来就算断了。总共多久不限：网慢的图大的也等得到。
const SILENCE_TIMEOUT: Duration = Duration::from_secs(20);
/// 解出来最多多高、矢量图画出来最长的边：竖着的长截图不把内存撑满。
const MAX_HEIGHT: u32 = 16_384;
const MAX_VECTOR_EDGE: u32 = 4096;

/// 要过的一张有了结果，交给 [`Pictures::put`](tondo_ui::markdown::Pictures::put)。
#[derive(Clone, Debug)]
pub struct PictureLoaded {
    pub wanted: PictureWanted,
    pub answer: PictureAnswer,
}

/// 供 `article` 里的图：前一样交给 [`Pictures`](tondo_ui::markdown::Pictures)，后一样在后台跑着，来一张交一张；文章关了
/// 就到头。
pub fn article_pictures(
    article: &Path,
) -> (
    impl Fn(PictureWanted) + 'static,
    impl Stream<Item = PictureLoaded> + Send + 'static,
) {
    let (ask, asked) = futures::channel::mpsc::unbounded();
    let folder = article.parent().expect("文章是文件，总在一个文件夹里");
    let supply = Arc::new(Supply {
        folder: folder.to_path_buf(),
        web: OnceLock::new(),
    });
    let loaded = asked
        .map(move |wanted| load(Arc::clone(&supply), wanted))
        .buffer_unordered(AT_ONCE);
    let fetch = move |wanted| {
        // 送不出去是后台那头随着文章关了，图没人要了。
        let _ = ask.unbounded_send(wanted);
    };
    (fetch, loaded)
}

struct Supply {
    folder: PathBuf,
    /// 真要下载了才建，一篇用一份：同一个网站的连接接着用。
    web: OnceLock<reqwest::Client>,
}

async fn load(supply: Arc<Supply>, wanted: PictureWanted) -> PictureLoaded {
    let answer = match supply.fetch(&wanted).await {
        Ok(here) => here,
        Err(reason) => PictureAnswer::Missing(reason),
    };
    PictureLoaded { wanted, answer }
}

/// 找到了的一张，还没解。
enum Found {
    File(PathBuf),
    Bytes(Vec<u8>),
}

impl Supply {
    async fn fetch(&self, wanted: &PictureWanted) -> Result<PictureAnswer, String> {
        let found = match on_the_web(&wanted.link) {
            true => Found::Bytes(self.download(&wanted.link).await?),
            false => {
                let (folder, link) = (self.folder.clone(), Arc::clone(&wanted.link));
                let find = tokio::task::spawn_blocking(move || find_file(&folder, &link));
                Found::File(find.await.map_err(|error| error.to_string())??)
            }
        };
        let turn = ORIGINAL_IMAGE_DECODE_SEMAPHORE.acquire().await;
        let _turn = turn.expect("排队的牌子一直在");
        found.decode(wanted).await
    }

    async fn download(&self, link: &str) -> Result<Vec<u8>, String> {
        let address = match link.starts_with("//") {
            true => format!("https:{link}"),
            false => link.to_owned(),
        };
        let web = self.web.get_or_init(|| {
            reqwest::Client::builder()
                .user_agent(concat!("Bennu/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(CONNECT_TIMEOUT)
                .read_timeout(SILENCE_TIMEOUT)
                .build()
                .expect("根证书和加密都编在程序里，设置是写死的")
        });
        let answer = web.get(address).send().await.map_err(web_failure)?;
        if !answer.status().is_success() {
            return Err(tr!("the website answered %1", answer.status().as_u16()));
        }
        let mut bytes = Vec::new();
        let mut pieces = answer.bytes_stream();
        while let Some(piece) = pieces.next().await {
            bytes.extend_from_slice(&piece.map_err(web_failure)?);
            if bytes.len() as u64 > DOWNLOAD_LIMIT_BYTES {
                let limit = format_file_size(DOWNLOAD_LIMIT_BYTES);
                return Err(tr!("larger than %1", limit));
            }
        }
        Ok(bytes)
    }
}

/// `link` 说的是哪个文件：先照字面在 `folder` 里找，没有再当网址的写法读（`%20`、后面跟着 `?…`、`file:`）。
fn find_file(folder: &Path, link: &str) -> Result<PathBuf, String> {
    let literal = folder.join(link);
    let folder = Url::from_directory_path(folder).expect("文章的路径是绝对的");
    let as_address = folder.join(link).ok();
    let as_address = as_address.and_then(|address| address.to_file_path().ok());
    [Some(literal), as_address]
        .into_iter()
        .flatten()
        .find(|path| path.is_file())
        .ok_or_else(|| tr!("file not found"))
}

fn web_failure(error: reqwest::Error) -> String {
    if error.is_timeout() {
        tr!("the website took too long to answer")
    } else if error.is_connect() {
        tr!("could not connect to the website")
    } else {
        error.to_string()
    }
}

impl Found {
    async fn decode(self, wanted: &PictureWanted) -> Result<PictureAnswer, String> {
        let failed = |error: sandboxed_decoding::DecodeError| error.to_string();
        let pool = DecoderPool::shared();
        let bound = DecodeBound::within(wanted.shown.unwrap_or(wanted.room), MAX_HEIGHT);
        let decoded = match &self {
            Found::File(path) => {
                let by_name = file_core::media_by_name(path).image_kind();
                // 名字认不出的按普通像素图试。
                let kind = match by_name.unwrap_or(ImageKind::Raster(RasterSource::Picture)) {
                    ImageKind::Vector => return draw_vector(SourceFile::open(path), wanted).await,
                    ImageKind::Raster(kind) => kind,
                };
                let decoded = pool.decode_picture(path, kind, bound).await;
                decoded.map_err(failed)?
            }
            Found::Bytes(bytes) => {
                let source = SourceFile::from_bytes(bytes);
                if is_markup(bytes) {
                    return draw_vector(source, wanted).await;
                }
                let source = source.map_err(|error| error.to_string())?;
                let kind = RasterSource::Picture;
                match pool.decode_image(&source, kind, bound).await {
                    Ok(BuiltinOutcome::Done(decoded)) => decoded,
                    Ok(BuiltinOutcome::NeedsFfmpeg { .. }) => {
                        return Err(tr!("this kind of picture is not supported"));
                    }
                    Err(error) => return Err(failed(error)),
                }
            }
        };
        let natural = (decoded.width as f32, decoded.height as f32);
        ready(decoded.pixels, natural).await
    }
}

/// 下载来的是不是矢量图：像素图没有一种以 `<` 开头。
fn is_markup(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    bytes.trim_ascii_start().starts_with(b"<")
}

/// 矢量图正好画成要显示的那么大，字和线条是清楚的。
async fn draw_vector(
    source: std::io::Result<SourceFile>,
    wanted: &PictureWanted,
) -> Result<PictureAnswer, String> {
    let source = source.map_err(|error| error.to_string())?;
    let pool = DecoderPool::shared();
    let info = pool.svg_info(&source).await;
    let info = info.map_err(|error| error.to_string())?;
    let own_width = (info.width * wanted.scale).min(wanted.room as f32);
    let width = wanted.shown.map_or(own_width, |shown| shown as f32);
    let height = width * info.height / info.width;
    let edge = (width.max(height).round() as u32).clamp(1, MAX_VECTOR_EDGE);
    let pixels = pool.svg_thumbnail(&source, edge).await;
    let pixels = pixels.map_err(|error| error.to_string())?;
    ready(pixels, (info.width, info.height)).await
}

/// 换成能直接画的样子：大图要几毫秒，不占界面的线程。
async fn ready(
    pixels: sandboxed_decoding::RgbaPixels,
    natural: (f32, f32),
) -> Result<PictureAnswer, String> {
    let image = tokio::task::spawn_blocking(move || {
        tondo::Image::from_rgba(pixels.width(), pixels.height(), pixels.into_bytes().into())
            .expect("像素是照这个宽高解出来的")
    });
    let image = image.await.map_err(|error| error.to_string())?;
    Ok(PictureAnswer::Here { image, natural })
}

#[cfg(test)]
#[path = "article_pictures_tests.rs"]
mod tests;
