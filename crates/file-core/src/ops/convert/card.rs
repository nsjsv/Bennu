//! 画屏幕的那块显卡能编哪几种视频：每种真编几帧、把画面解回来核对大小，才算会。
//!
//! 光看 ffmpeg 列没列、驱动报没报不够：有的卡报了会编，编出来的画面比原来大一圈、多出黑边（宽高没对齐到它的块时）。

use std::process::{Output, Stdio};
use std::time::Duration;

use display_renderer::{VideoCard, CUDA_IN_PCI_ORDER};
use futures_util::future::join_all;
use tokio::io::AsyncWriteExt;
use tokio::sync::OnceCell;
use tokio::time::timeout;

use super::command_plan::card_probe_args;
use super::media_tools::FFPROBE_TOOL_CANDIDATES;
use super::VideoEncoder;

/// 试编画面的宽高：哪一边都不是 16、64 的倍数，对不齐的毛病才露得出来。
pub(super) const PROBE_SIZE: (u32, u32) = (854, 480);
/// 坏驱动会一直卡着不出帧，而转换对话框在等探测的结果。正常的卡一种不到 0.3 秒。
const PROBE_TIME_LIMIT: Duration = Duration::from_secs(3);

/// 卡上哪个部件编。较新的 Intel 核显只剩省电的那个，要点名才用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EncodingUnit {
    Main,
    LowPower,
}

/// 一块卡和它真会编的几种。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CardEncoding {
    card: VideoCard,
    encoders: Vec<(VideoEncoder, EncodingUnit)>,
}

/// 在哪块卡的哪个部件上，用哪种编码器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CardEncoder<'a> {
    pub encoder: VideoEncoder,
    pub unit: EncodingUnit,
    pub card: &'a VideoCard,
}

impl CardEncoding {
    pub(super) fn new(card: VideoCard, encoders: Vec<(VideoEncoder, EncodingUnit)>) -> Self {
        Self { card, encoders }
    }

    pub(super) fn encoder(&self, wanted: VideoEncoder) -> Option<CardEncoder<'_>> {
        self.encoders
            .iter()
            .find(|(encoder, _)| *encoder == wanted)
            .map(|&(encoder, unit)| CardEncoder {
                encoder,
                unit,
                card: &self.card,
            })
    }
}

/// 只试一次，留到进程结束：卡会什么不会变，万一哪次编不了，转换自己会换 CPU。
pub(super) async fn card_encoding(ffmpeg_command: &str) -> Option<CardEncoding> {
    static FOUND: OnceCell<Option<CardEncoding>> = OnceCell::const_new();
    FOUND
        .get_or_init(|| probe_card_encoding(ffmpeg_command))
        .await
        .clone()
}

async fn probe_card_encoding(ffmpeg_command: &str) -> Option<CardEncoding> {
    let card = VideoCard::painting_the_screen()?;
    let probes = VideoEncoder::on_card(&card)
        .iter()
        .map(|&encoder| working_unit(ffmpeg_command, &card, encoder));
    let encoders: Vec<_> = join_all(probes).await.into_iter().flatten().collect();
    (!encoders.is_empty()).then(|| CardEncoding::new(card, encoders))
}

async fn working_unit(
    ffmpeg_command: &str,
    card: &VideoCard,
    encoder: VideoEncoder,
) -> Option<(VideoEncoder, EncodingUnit)> {
    let units: &[EncodingUnit] = match card {
        VideoCard::Vaapi { .. } => &[EncodingUnit::Main, EncodingUnit::LowPower],
        VideoCard::Cuda { .. } => &[EncodingUnit::Main],
    };
    for &unit in units {
        let trial = CardEncoder {
            encoder,
            unit,
            card,
        };
        // 编不出来才换下一个部件；编出来了、大小不对的，是这块卡的毛病。
        if let Some(encoded) = tool_output(ffmpeg_command, &card_probe_args(trial), &[]).await {
            return keeps_the_size(&encoded).await.then_some((encoder, unit));
        }
    }
    None
}

async fn keeps_the_size(encoded: &[u8]) -> bool {
    let [ffprobe_command] = FFPROBE_TOOL_CANDIDATES;
    let read_back = [
        "-v",
        "error",
        "-show_entries",
        "frame=width,height",
        "-of",
        "csv=p=0",
        "pipe:0",
    ]
    .map(str::to_owned);
    let Some(frames) = tool_output(ffprobe_command, &read_back, encoded).await else {
        return false;
    };
    let (width, height) = PROBE_SIZE;
    let expected = format!("{width},{height}");
    let frames = String::from_utf8_lossy(&frames);
    let mut sizes = frames.split_whitespace().peekable();
    sizes.peek().is_some() && sizes.all(|size| size.trim_end_matches(',') == expected)
}

/// 跑完的标准输出；起不来、退出码不是 0、卡住了都是「不会」。不受限：喂的是自己造的画面，而 N 卡的驱动模块没
/// 装上时要靠它带特权的小程序装，受限以后提不了权；这里装好了，后面受限的编码才用得上。
async fn tool_output(command: &str, args: &[String], input: &[u8]) -> Option<Vec<u8>> {
    let mut child = tool_confinement::file_operation_command(command)
        .args(args)
        .env(CUDA_IN_PCI_ORDER.0, CUDA_IN_PCI_ORDER.1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take().expect("上面接了管道");
    let feed = async move {
        // 对方提前退出时写不进去，看它的退出码就知道了。
        let _ = stdin.write_all(input).await;
    };
    let finish = async { tokio::join!(feed, child.wait_with_output()).1 };
    let Output { status, stdout, .. } = timeout(PROBE_TIME_LIMIT, finish).await.ok()?.ok()?;
    status.success().then_some(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 这台机器的卡会编哪几种、试了多久（`cargo test this_machine_encodes -- --ignored --nocapture`）。
    #[tokio::test]
    #[ignore = "看真机器时手动跑"]
    async fn this_machine_encodes_with() {
        let started = std::time::Instant::now();
        let found = probe_card_encoding("ffmpeg").await;
        println!("{found:?}，试了 {:?}", started.elapsed());
    }
}
