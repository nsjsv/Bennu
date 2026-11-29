//! 内置解码器不认的图片（HEIC、JPEG XL、PSD、TGA、EXR……）交给 ffmpeg：先用 ffprobe 看清
//! 要解哪一路（HEIC 的大图是拼起来的，要按拼图组解；同一文件里还有缩略图），再让 ffmpeg
//! 按要的大小直接出 RGBA。ffmpeg 会按文件记的方向自己转正。
//!
//! ffmpeg 是单独的进程（怎么限制它见 `11-28-confined-preview-tools`）；主程序这边只读它写出的 PAM：
//! 几行固定的头加原始像素，读多少有上限。

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::process::Stdio;

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tool_confinement::ToolAccess;

use crate::budget::{MemoryBudget, DECODER_PROCESS_BYTES};
use crate::protocol::{DecodeBound, PixelSize};
use crate::RgbaPixels;

#[derive(Debug, thiserror::Error)]
pub enum FfmpegStillError {
    #[error("ffmpeg is needed to show this image but is not installed")]
    Missing,
    #[error("ffmpeg could not decode this image: {0}")]
    Failed(String),
    #[error("could not run ffmpeg: {0}")]
    Io(#[from] io::Error),
    #[error("this picture is too large to show")]
    TooLarge,
}

/// ffprobe 的输出：普通图片几十行；2 亿像素的手机拼图有上千块，每块都列一遍，几 MB。
/// 再多说明不是图片，不再往下读。
const PROBE_OUTPUT_LIMIT: u64 = 32 * 1024 * 1024;
const ERROR_DETAIL_LIMIT: usize = 400;

/// ffprobe 看到的要解的那一路：滤镜输入写法和转正后的尺寸。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StillPlan {
    input: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub(crate) async fn probe(
    path: &Path,
    budget: &MemoryBudget,
) -> Result<StillPlan, FfmpegStillError> {
    // ffprobe 读流信息时也解一帧（HEIC、TIFF 实测 54～74 MB），同样算进解码预算。
    let _reservation = budget.reserve(DECODER_PROCESS_BYTES).await;
    let mut child = spawn(
        tool_confinement::command("ffprobe", &ToolAccess::reading(path))
            .args([
                "-v",
                "error",
                "-show_streams",
                "-show_stream_groups",
                "-of",
                "flat",
            ])
            .arg(path)
            .stderr(Stdio::null()),
    )?;
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .expect("stdout is piped")
        .take(PROBE_OUTPUT_LIMIT)
        .read_to_end(&mut output)
        .await?;
    let status = child.wait().await?;
    if !status.success() {
        return Err(FfmpegStillError::Failed(format!(
            "ffprobe exited with {status}"
        )));
    }
    plan_from_probe(&String::from_utf8_lossy(&output))
        .ok_or_else(|| FfmpegStillError::Failed("no picture in this file".to_owned()))
}

/// 拼图组（HEIC 大图）优先，标了默认的优先；没有拼图就取标了默认的、否则最大的那张。
fn plan_from_probe(output: &str) -> Option<StillPlan> {
    let fields: HashMap<&str, &str> = output
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key, value.trim_matches('"')))
        .collect();
    let number = |key: String| {
        fields
            .get(key.as_str())
            .and_then(|value| value.parse::<i64>().ok())
    };

    let mut best_group: Option<(bool, StillPlan)> = None;
    for index in 0.. {
        let prefix = format!("stream_groups.stream_group.{index}");
        let Some(kind) = fields.get(format!("{prefix}.type").as_str()) else {
            break;
        };
        if *kind != "Tile Grid" {
            continue;
        }
        let component = format!("{prefix}.components.component.0");
        let (Some(width), Some(height)) = (
            number(format!("{component}.width")),
            number(format!("{component}.height")),
        ) else {
            continue;
        };
        // 拼图的旋转（手机竖拍）只写成组里的显示矩阵，没有 rotation 这一项。
        let quarter_turn = (0..8).any(|side| {
            fields
                .get(format!("{component}.side_data_list.side_data.{side}.displaymatrix").as_str())
                .is_some_and(|matrix| display_matrix_turns_quarter(matrix))
        });
        let (width, height) = if quarter_turn {
            (height, width)
        } else {
            (width, height)
        };
        let is_default = number(format!("{prefix}.disposition.default")) == Some(1);
        let plan = StillPlan {
            input: format!("0:g:{index}"),
            width: u32::try_from(width).ok()?,
            height: u32::try_from(height).ok()?,
        };
        if best_group
            .as_ref()
            .is_none_or(|(best_default, _)| is_default && !best_default)
        {
            best_group = Some((is_default, plan));
        }
    }
    if let Some((_, plan)) = best_group {
        return Some(plan);
    }

    let mut best_stream: Option<(bool, u64, StillPlan)> = None;
    for index in 0.. {
        let prefix = format!("streams.stream.{index}");
        let Some(kind) = fields.get(format!("{prefix}.codec_type").as_str()) else {
            break;
        };
        if *kind != "video" {
            continue;
        }
        let (Some(width), Some(height)) = (
            number(format!("{prefix}.width")),
            number(format!("{prefix}.height")),
        ) else {
            continue;
        };
        let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
        // 一路的附加数据只有寥寥几项，旋转记在其中某项里。
        let quarter_turn = (0..8)
            .filter_map(|side| number(format!("{prefix}.side_data_list.side_data.{side}.rotation")))
            .any(|rotation| rotation.rem_euclid(180) == 90);
        let (width, height) = if quarter_turn {
            (height, width)
        } else {
            (width, height)
        };
        let is_default = number(format!("{prefix}.disposition.default")) == Some(1);
        let area = u64::from(width) * u64::from(height);
        let better = best_stream
            .as_ref()
            .is_none_or(|(best_default, best_area, _)| {
                (is_default, area) > (*best_default, *best_area)
            });
        if better {
            best_stream = Some((
                is_default,
                area,
                StillPlan {
                    input: format!("0:{index}"),
                    width,
                    height,
                },
            ));
        }
    }
    best_stream.map(|(_, _, plan)| plan)
}

/// ffprobe 把显示矩阵写成三行 `00000000: a b u`；第一行 a 为 0、b 不为 0 就是转了四分之一圈。
fn display_matrix_turns_quarter(matrix: &str) -> bool {
    let values: Vec<i64> = matrix
        .replace("\\n", "\n")
        .lines()
        .filter_map(|line| line.split_once(':'))
        .flat_map(|(_, row)| {
            row.split_whitespace()
                .filter_map(|value| value.parse().ok())
        })
        .collect();
    matches!(values.as_slice(), [a, b, ..] if *a == 0 && *b != 0)
}

/// 和内置解码器同一个内存上限（`image::Limits` 的默认值）：全尺寸解一张巨幅 EXR 不该把内存吃光。
const MAX_PIXEL_BYTES: u64 = 512 << 20;
/// PAM 头只有几行。
const MAX_PAM_HEADER_BYTES: u64 = 4096;

/// 按计划解一张，最大不超过 `bound`（只缩不放）。
pub(crate) async fn decode(
    path: &Path,
    plan: &StillPlan,
    bound: DecodeBound,
    budget: &MemoryBudget,
) -> Result<RgbaPixels, FfmpegStillError> {
    let (width, height) = bound.fit(plan.width, plan.height);
    let pixel_bytes = u64::from(width) * u64::from(height) * 4;
    if pixel_bytes > MAX_PIXEL_BYTES {
        return Err(FfmpegStillError::TooLarge);
    }
    let (max_width, max_height) = (bound.max_width(), bound.max_height());
    // 缩放框用表达式按实际出来的画面算（ffmpeg 已经按方向转正），探测的尺寸万一没对上方向也不会把图拉变形。
    let filter = if (width, height) == (plan.width, plan.height) {
        format!("[{}]format=rgba", plan.input)
    } else {
        format!(
            "[{}]scale=w='min(iw,{})':h='min(ih,{})':force_original_aspect_ratio=decrease:flags=area,format=rgba",
            plan.input, max_width, max_height
        )
    };
    // ffmpeg 进程和读回来的整张像素都算进共享的解码预算。
    let _reservation = budget.reserve(DECODER_PROCESS_BYTES + pixel_bytes).await;
    let mut child = spawn(
        tool_confinement::command("ffmpeg", &ToolAccess::reading(path))
            .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-i"])
            .arg(path)
            .args(["-filter_complex", &filter])
            .args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "pam", "-"])
            .stderr(Stdio::piped()),
    )?;
    // 只读要的那么多：被坏文件带偏的 ffmpeg 写多少都不会把主程序的内存撑爆。
    let mut stdout = Vec::new();
    child
        .stdout
        .take()
        .expect("stdout is piped")
        .take(pixel_bytes + MAX_PAM_HEADER_BYTES)
        .read_to_end(&mut stdout)
        .await?;
    let mut stderr = Vec::new();
    if let Some(pipe) = child.stderr.take() {
        let _ = pipe
            .take(ERROR_DETAIL_LIMIT as u64 * 4)
            .read_to_end(&mut stderr)
            .await;
    }
    let status = child.wait().await?;
    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr);
        let detail: String = detail.trim().chars().take(ERROR_DETAIL_LIMIT).collect();
        return Err(FfmpegStillError::Failed(if detail.is_empty() {
            format!("ffmpeg exited with {status}")
        } else {
            detail
        }));
    }
    let pixels = rgba_from_pam(stdout)?;
    if !bound.contains(pixels.width(), pixels.height()) {
        return Err(FfmpegStillError::Failed(
            "ffmpeg wrote a larger picture than asked for".to_owned(),
        ));
    }
    Ok(pixels)
}

fn spawn(command: &mut Command) -> Result<tokio::process::Child, FfmpegStillError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    match command.spawn() {
        Ok(child) => Ok(child),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(FfmpegStillError::Missing),
        Err(error) => Err(error.into()),
    }
}

/// PAM 头是几行 `键 值`，以 `ENDHDR` 结束；后面紧跟 RGBA 像素。
fn rgba_from_pam(mut bytes: Vec<u8>) -> Result<RgbaPixels, FfmpegStillError> {
    let malformed = || FfmpegStillError::Failed("ffmpeg wrote an unreadable picture".to_owned());
    let marker = b"ENDHDR\n";
    let header_end = bytes
        .windows(marker.len())
        .position(|window| window == marker)
        .ok_or_else(malformed)?
        + marker.len();
    let header = std::str::from_utf8(&bytes[..header_end]).map_err(|_| malformed())?;
    let field = |name: &str| {
        header
            .lines()
            .find_map(|line| line.strip_prefix(name)?.trim().parse::<u32>().ok())
    };
    let (Some(width), Some(height), Some(4), Some(255)) = (
        field("WIDTH"),
        field("HEIGHT"),
        field("DEPTH"),
        field("MAXVAL"),
    ) else {
        return Err(malformed());
    };
    bytes.drain(..header_end);
    RgbaPixels::from_vec(PixelSize { width, height }, bytes).ok_or_else(malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_group_wins_over_its_tiles() {
        let output = "\
stream_groups.stream_group.0.index=0
stream_groups.stream_group.0.type=\"Tile Grid\"
stream_groups.stream_group.0.components.component.0.width=2560
stream_groups.stream_group.0.components.component.0.height=1440
stream_groups.stream_group.0.disposition.default=1
streams.stream.0.codec_type=\"video\"
streams.stream.0.width=1280
streams.stream.0.height=720
";
        assert_eq!(
            plan_from_probe(output),
            Some(StillPlan {
                input: "0:g:0".to_owned(),
                width: 2560,
                height: 1440
            })
        );
    }

    #[test]
    fn a_rotated_grid_swaps_its_size() {
        let output = r#"stream_groups.stream_group.0.type="Tile Grid"
stream_groups.stream_group.0.components.component.0.width=4032
stream_groups.stream_group.0.components.component.0.height=3024
stream_groups.stream_group.0.components.component.0.side_data_list.side_data.1.side_data_type="Display Matrix"
stream_groups.stream_group.0.components.component.0.side_data_list.side_data.1.displaymatrix="\n00000000:            0       65536           0\n00000001:       -65536           0           0\n00000002:            0           0  1073741824\n"
"#;
        assert_eq!(
            plan_from_probe(output),
            Some(StillPlan {
                input: "0:g:0".to_owned(),
                width: 3024,
                height: 4032
            })
        );
    }

    #[test]
    fn default_stream_wins_and_quarter_turns_swap_the_size() {
        let output = "\
streams.stream.0.codec_type=\"video\"
streams.stream.0.width=320
streams.stream.0.height=212
streams.stream.0.disposition.default=0
streams.stream.1.codec_type=\"video\"
streams.stream.1.width=1280
streams.stream.1.height=854
streams.stream.1.disposition.default=1
streams.stream.1.side_data_list.side_data.0.side_data_type=\"Display Matrix\"
streams.stream.1.side_data_list.side_data.0.rotation=-90
";
        assert_eq!(
            plan_from_probe(output),
            Some(StillPlan {
                input: "0:1".to_owned(),
                width: 854,
                height: 1280
            })
        );
        assert_eq!(
            plan_from_probe("streams.stream.0.codec_type=\"audio\"\n"),
            None
        );
    }

    #[test]
    fn reads_pam_pixels() {
        let mut bytes =
            b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n".to_vec();
        bytes.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        let image = rgba_from_pam(bytes).expect("valid PAM");
        assert_eq!((image.width(), image.height()), (2, 1));
        assert_eq!(&image.as_bytes()[4..], [5, 6, 7, 8]);
        assert!(rgba_from_pam(b"P7\nWIDTH 2\nENDHDR\n".to_vec()).is_err());
    }
}
