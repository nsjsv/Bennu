//! 转换前要从源文件里知道的事，一次 ffprobe 读齐：时长、带没带旋转标记、按什么颜色记的。

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use super::media_tools::{locate_media_tool, source_access, FFPROBE_TOOL_CANDIDATES};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFacts {
    /// 有的容器里没写。
    pub duration: Option<Duration>,
    /// 纯音频没有画面。
    pub(super) picture: Option<PictureFacts>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PictureFacts {
    /// 手机竖着拍的：画面横着存，另带一个旋转标记。
    pub is_marked_rotated: bool,
    /// 亮度按 HDR 的曲线（PQ、HLG）记。
    pub is_hdr: bool,
    /// 源没写明的几项颜色，按惯例补上的滤镜；都写明了就没有。
    pub missing_color_tags: Option<String>,
}

/// 读不了（没有 ffprobe、不是媒体文件）时为 `None`。
pub async fn media_facts(path: &Path) -> Option<MediaFacts> {
    let ffprobe_command = locate_media_tool(&FFPROBE_TOOL_CANDIDATES).await?;
    let output = tool_confinement::command(ffprobe_command, &source_access())
        .args(["-v", "error", "-select_streams", "V:0", "-show_entries"])
        .arg(
            "format=duration:\
             stream=width,height,color_space,color_transfer,color_primaries:\
             stream_side_data=rotation",
        )
        .args(["-of", "default=noprint_wrappers=1"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    output
        .status
        .success()
        .then(|| read_facts(&String::from_utf8_lossy(&output.stdout)))
}

/// `listing` 是一行一个 `键=值`。
fn read_facts(listing: &str) -> MediaFacts {
    let field = |name: &str| {
        listing
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.trim())
    };
    let size = |name| field(name).and_then(|value| value.parse::<u32>().ok());
    let duration = field("duration")
        .and_then(|value| value.parse::<f64>().ok())
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .filter(|duration| !duration.is_zero());
    let picture = size("width").zip(size("height")).map(|(width, height)| {
        let tag = |name| field(name).filter(|value| !matches!(*value, "unknown" | "reserved"));
        let transfer = tag("color_transfer");
        PictureFacts {
            is_marked_rotated: field("rotation").is_some_and(|angle| angle != "0"),
            is_hdr: matches!(transfer, Some("smpte2084" | "arib-std-b67")),
            missing_color_tags: missing_color_tags(
                (width, height),
                tag("color_space"),
                transfer,
                tag("color_primaries"),
            ),
        }
    });
    MediaFacts { duration, picture }
}

/// 很多文件只写了一项、或者一项都没写。缺的照写了的那项配；一项都没有时按大小：高清 BT.709，标清 BT.601，播放器也
/// 都这么认。
fn missing_color_tags(
    (width, height): (u32, u32),
    matrix: Option<&str>,
    transfer: Option<&str>,
    primaries: Option<&str>,
) -> Option<String> {
    let wide =
        primaries == Some("bt2020") || matches!(transfer, Some("smpte2084" | "arib-std-b67"));
    let (usual_matrix, usual_primaries, usual_transfer) = match matrix {
        Some("bt2020nc" | "bt2020c") => ("bt2020nc", "bt2020", "bt2020-10"),
        Some("smpte170m" | "bt470bg" | "fcc") => ("smpte170m", "smpte170m", "smpte170m"),
        Some(_) => ("bt709", "bt709", "bt709"),
        None if wide => ("bt2020nc", "bt2020", "bt2020-10"),
        None if width >= 1280 || height > 576 => ("bt709", "bt709", "bt709"),
        None => ("smpte170m", "smpte170m", "smpte170m"),
    };
    let missing: Vec<String> = [
        ("colorspace", matrix, usual_matrix),
        ("color_primaries", primaries, usual_primaries),
        ("color_trc", transfer, usual_transfer),
    ]
    .into_iter()
    .filter(|(_, written, _)| written.is_none())
    .map(|(name, _, usual)| format!("{name}={usual}"))
    .collect();
    (!missing.is_empty()).then(|| format!("setparams={}", missing.join(":")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(listing: &str) -> PictureFacts {
        read_facts(listing).picture.expect("a picture")
    }

    #[test]
    fn a_probe_listing_gives_the_length_the_rotation_and_the_colors() {
        let phone = "width=1920\nheight=1080\ncolor_space=bt709\ncolor_transfer=bt709\n\
                     color_primaries=bt709\nrotation=-90\nduration=1.220000\n";
        assert_eq!(
            read_facts(phone),
            MediaFacts {
                duration: Some(Duration::from_millis(1220)),
                picture: Some(PictureFacts {
                    is_marked_rotated: true,
                    is_hdr: false,
                    missing_color_tags: None,
                }),
            }
        );
        let song = read_facts("duration=N/A\n");
        assert_eq!((song.duration, song.picture), (None, None));
    }

    #[test]
    fn colors_the_source_leaves_out_follow_what_it_does_say_and_then_its_size() {
        let tags = |listing| picture(listing).missing_color_tags;
        assert_eq!(
            tags("width=640\nheight=360\ncolor_space=unknown\n").as_deref(),
            Some("setparams=colorspace=smpte170m:color_primaries=smpte170m:color_trc=smpte170m")
        );
        assert_eq!(
            tags("width=1920\nheight=800\n").as_deref(),
            Some("setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709")
        );
        assert_eq!(
            tags("width=640\nheight=360\ncolor_space=bt709\n").as_deref(),
            Some("setparams=color_primaries=bt709:color_trc=bt709")
        );
        let hdr = "width=640\nheight=360\ncolor_transfer=smpte2084\n";
        assert!(picture(hdr).is_hdr);
        assert_eq!(
            tags(hdr).as_deref(),
            Some("setparams=colorspace=bt2020nc:color_primaries=bt2020")
        );
    }
}
