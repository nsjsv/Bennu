//! 封面：优先文件里内嵌的（ffmpeg 原样拷出那条图片流，不重新编码），没有就找同目录里
//! 播放器约定俗成的封面图。在受限的解码进程里解、缩到预览用得上的尺寸，内嵌的 3000 像素大图不常驻
//! 内存。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use bennu_ui_types::image;
use sandboxed_decoding::protocol::{DecodeBound, RasterSource};
use sandboxed_decoding::{BuiltinOutcome, DecoderPool, SourceFile};
use tokio::io::AsyncReadExt;
use tool_confinement::ToolAccess;

const COVER_MAX_EDGE: u32 = 512;
/// 内嵌封面最多读这么多：被坏文件带偏的 ffmpeg 写多少都不会撑爆内存。
const MAX_EMBEDDED_COVER_BYTES: u64 = 64 << 20;
/// 按优先级排：cover 最常见，其次 folder（Windows 媒体播放器写的）、front、album。
const FOLDER_COVER_STEMS: [&str; 5] = ["cover", "folder", "front", "album", "albumart"];
const FOLDER_COVER_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

pub(crate) async fn load_audio_cover(
    path: PathBuf,
    embedded_stream: Option<usize>,
) -> Option<image::Handle> {
    let embedded = match embedded_stream {
        Some(stream) => embedded_cover_bytes(&path, stream).await,
        None => None,
    };
    let source = match embedded {
        Some(bytes) => SourceFile::from_bytes(&bytes).ok()?,
        None => {
            let cover = tokio::task::spawn_blocking(move || folder_cover_path(&path))
                .await
                .ok()??;
            SourceFile::open(&cover).ok()?
        }
    };
    cover_handle(&source).await
}

async fn embedded_cover_bytes(path: &Path, stream: usize) -> Option<Vec<u8>> {
    let mut child = tool_confinement::command("ffmpeg", &ToolAccess::reading(path))
        .args(["-nostdin", "-hide_banner", "-v", "error", "-i"])
        .arg(path)
        .arg("-map")
        .arg(format!("0:{stream}"))
        .args(["-c", "copy", "-frames:v", "1", "-f", "image2pipe", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()?
        .take(MAX_EMBEDDED_COVER_BYTES)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    let status = child.wait().await.ok()?;
    (status.success() && !bytes.is_empty()).then_some(bytes)
}

fn folder_cover_path(audio: &Path) -> Option<PathBuf> {
    let directory = audio.parent()?;
    std::fs::read_dir(directory)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let rank = folder_cover_rank(&path)?;
            Some((rank, path))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, path)| path)
}

/// 名字（不分大小写，允许隐藏文件的前导点）在约定表里的位置；不是封面图返回 None。
fn folder_cover_rank(path: &Path) -> Option<usize> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if !FOLDER_COVER_EXTENSIONS.contains(&extension.as_str()) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?.to_ascii_lowercase();
    let stem = stem.trim_start_matches('.');
    FOLDER_COVER_STEMS
        .iter()
        .position(|candidate| *candidate == stem)
}

async fn cover_handle(source: &SourceFile) -> Option<image::Handle> {
    let bound = DecodeBound::within(COVER_MAX_EDGE, COVER_MAX_EDGE);
    match DecoderPool::shared()
        .decode_image(source, RasterSource::Picture, bound)
        .await
    {
        Ok(BuiltinOutcome::Done(decoded)) => Some(image::Handle::from_rgba(
            decoded.pixels.width(),
            decoded.pixels.height(),
            decoded.pixels.into_bytes(),
        )),
        Ok(BuiltinOutcome::NeedsFfmpeg { .. }) => None,
        Err(error) => {
            tracing::debug!(target: "bennu_preview::audio", %error, "audio cover could not be decoded");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_covers_are_ranked_by_convention() {
        assert_eq!(folder_cover_rank(Path::new("/m/Cover.JPG")), Some(0));
        assert_eq!(folder_cover_rank(Path::new("/m/.folder.png")), Some(1));
        assert_eq!(folder_cover_rank(Path::new("/m/AlbumArt.webp")), Some(4));
        assert_eq!(folder_cover_rank(Path::new("/m/cover.txt")), None);
        assert_eq!(folder_cover_rank(Path::new("/m/scan.jpg")), None);
    }

    #[test]
    fn folder_cover_prefers_cover_over_folder() {
        let directory = tempfile::tempdir().expect("temp dir");
        for name in ["song.flac", "Folder.jpg", "cover.png", "notes.txt"] {
            std::fs::write(directory.path().join(name), b"x").expect("write fixture");
        }
        assert_eq!(
            folder_cover_path(&directory.path().join("song.flac")),
            Some(directory.path().join("cover.png"))
        );
    }

    #[tokio::test]
    async fn large_covers_are_shrunk_for_display() {
        let mut encoded = Vec::new();
        ::image::DynamicImage::new_rgb8(1200, 600)
            .write_to(
                &mut std::io::Cursor::new(&mut encoded),
                ::image::ImageFormat::Png,
            )
            .expect("encode png");
        let source = SourceFile::from_bytes(&encoded).expect("memfd");
        let handle = cover_handle(&source).await.expect("decode cover");
        let image::Handle::Rgba { width, height, .. } = handle else {
            panic!("rgba handle");
        };
        assert_eq!((width, height), (512, 256));
    }

    #[tokio::test]
    async fn embedded_cover_is_copied_out_of_the_audio_file() {
        let directory = tempfile::tempdir().expect("temp dir");
        if crate::audio_preview::test_fixtures::sine_fixture(directory.path(), "probe.wav", 1)
            .is_none()
        {
            return;
        }
        let song = directory.path().join("with-cover.mp3");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=1",
            ])
            .args(["-f", "lavfi", "-i", "color=c=red:s=64x48:d=1"])
            .args([
                "-map",
                "0:a",
                "-map",
                "1:v",
                "-c:a",
                "libmp3lame",
                "-c:v",
                "mjpeg",
            ])
            .args(["-frames:v", "1", "-disposition:v", "attached_pic"])
            .arg(&song)
            .status()
            .expect("run ffmpeg");
        assert!(status.success());

        let bytes = embedded_cover_bytes(&song, 1)
            .await
            .expect("embedded cover");
        let source = SourceFile::from_bytes(&bytes).expect("memfd");
        let image::Handle::Rgba { width, height, .. } =
            cover_handle(&source).await.expect("decode")
        else {
            panic!("rgba handle");
        };
        assert_eq!((width, height), (64, 48));
    }
}
