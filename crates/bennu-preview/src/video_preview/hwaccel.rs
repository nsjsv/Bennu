//! 视频硬解跟着正在画屏幕的那块卡走：窗口本来就在这块卡上画（启动时把渲染钉在它上面），
//! 解码也在它上面，按它的驱动选接口——Mesa 系（Intel、AMD……）用 VAAPI，NVIDIA 专有驱动用
//! NVDEC（CUDA）。
//!
//! 不用 ffmpeg 的默认设备：多显卡机器上默认是第一块卡，常是断电的独显——每起一次 ffmpeg
//! （打开、跳转）都要把它唤醒（实测 2.4 秒），它还可能解不了这种编码、最后照样退回 CPU，白白
//! 耗电。正在画屏幕的卡肯定醒着，建设备只要几十毫秒；某种编码这块卡解不了时 ffmpeg 自己退回
//! CPU，代价也只有这几十毫秒。
//!
//! 探测在后台做（打开第一个视频时开始，和读视频信息并行）。第一段出帧最多等它一小会儿（通常已经探完了）：不等的话第一个
//! 视频整段都是 CPU 解。建设备太慢的（每次起 ffmpeg、每次跳转都要付一遍）不用。
//!
//! 画面比屏幕大时（4K 视频、1440p 屏幕）让 VAAPI 顺手缩好再取回来：4K 60 帧取回原大再在 CPU 上缩，一秒要花两个核；在卡上缩
//! 只搬缩好的，省八成多。驱动会不会缩、颜色对不对因卡而异，先拿一小块已知颜色试过才用。

use std::path::Path;
use std::process::Stdio;
use std::sync::Once;
use std::time::{Duration, Instant};

use display_renderer::{VideoCard, CUDA_IN_PCI_ORDER};
use tokio::sync::SetOnce;
use tokio::time::timeout;
use tool_confinement::ToolAccess;

use crate::video_preview::frames::pixel_format;
use crate::video_surface::SampleDepth;

/// 探测进程（含建设备）超过这么久就不用硬解。醒着的卡起进程加建设备几十毫秒，唤醒断电的卡要
/// 好几秒，两者差得很远，这个上限只为挡住后一种。
const MAX_PROBE_TIME: Duration = Duration::from_millis(300);

/// 在哪块卡上解，`scales` 是试过能在卡上缩、颜色也对。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HardwareDecoder {
    pub(crate) card: VideoCard,
    pub(crate) scales: bool,
}

impl HardwareDecoder {
    /// 解码命令里写在 `-i` 之前的参数。
    pub(crate) fn input_arguments(&self) -> Vec<String> {
        self.card.decoding_arguments()
    }

    /// 能在卡上缩的话，缩成 `width × height`、按 `pixel_format`（nv12、p010）取回来的滤镜。解出来的帧要留在卡上，
    /// [`Self::input_arguments`] 后面再加 [`KEEP_FRAMES_ON_CARD`]。
    pub(crate) fn scale_filter(
        &self,
        width: u32,
        height: u32,
        pixel_format: &str,
    ) -> Option<String> {
        self.scales
            .then(|| vaapi_scale_filter(width, height, pixel_format))
    }
}

/// 解出来的帧留在卡上，交给卡上的滤镜。
pub(crate) const KEEP_FRAMES_ON_CARD: [&str; 4] =
    ["-hwaccel_output_format", "vaapi", "-filter_hw_device", "hw"];

/// 这种编码卡解不了时 ffmpeg 自己退回 CPU 解，来的就是内存里的帧：先传上去，已经在卡上的 `hwupload` 原样放过。
fn vaapi_scale_filter(width: u32, height: u32, pixel_format: &str) -> String {
    format!(
        "format={pixel_format}|vaapi,hwupload,\
         scale_vaapi=w={width}:h={height}:format={pixel_format}:mode=hq:out_range=tv,\
         hwdownload,format={pixel_format}"
    )
}

static STARTED: Once = Once::new();
static DECODER: SetOnce<Option<HardwareDecoder>> = SetOnce::const_new();

/// 开始在后台探测（只探一次），不阻塞调用方。
pub fn start_detection() {
    STARTED.call_once(|| {
        let set = |found| DECODER.set(found).expect("只探一次");
        let probing = std::thread::Builder::new()
            .name("video-hwaccel-probe".to_owned())
            .spawn(move || set(detect()));
        // 起不了线程就不探，一直用 CPU 解。
        if probing.is_err() {
            set(None);
        }
    });
}

/// 探好且能用的硬解，正在探就等一小会儿。没去探、等不到、不能用都是 None（用 CPU 解）。
pub(crate) async fn decoder() -> Option<&'static HardwareDecoder> {
    if !STARTED.is_completed() {
        return None;
    }
    timeout(MAX_PROBE_TIME, DECODER.wait()).await.ok()?.as_ref()
}

fn detect() -> Option<HardwareDecoder> {
    let card = VideoCard::painting_the_screen()?;
    let (opens, scales) = match &card {
        // 几样一起试：一样一样来，第一个视频要多等一倍多的时间。
        VideoCard::Vaapi { render_node } => std::thread::scope(|scope| {
            let scaling = SampleDepth::ALL
                .map(|depth| scope.spawn(move || scales_true_to_color(render_node, depth)));
            let opens = opens_quickly(&card);
            let scales = scaling.map(|probe| probe.join().expect("试缩放不会崩"));
            (opens, scales == [true; 2])
        }),
        VideoCard::Cuda { .. } => (opens_quickly(&card), false),
    };
    opens.then_some(HardwareDecoder { card, scales })
}

/// 和播放时同样的限制下试：限制下用不了显卡，就当没有硬解，播放走 CPU。
fn opens_quickly(card: &VideoCard) -> bool {
    let started = Instant::now();
    let opens = tool_confinement::std_command("ffmpeg", &ToolAccess::system_only().with_gpu())
        .args(["-nostdin", "-hide_banner", "-v", "quiet", "-init_hw_device"])
        .arg(card.device_spec())
        .args(["-f", "lavfi", "-i", "nullsrc=s=16x16:d=0.04"])
        .args(["-frames:v", "1", "-f", "null", "-"])
        .env(CUDA_IN_PCI_ORDER.0, CUDA_IN_PCI_ORDER.1)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    opens && started.elapsed() <= MAX_PROBE_TIME
}

/// 一块红（和中间值都不沾边，错了看得出来）在卡上缩小一半，取回来还是不是那个红。
fn scales_true_to_color(render_node: &Path, depth: SampleDepth) -> bool {
    const SIDE: u32 = 128;
    // BT.601 有限范围的纯红：Y 81、Cb 90、Cr 240；驱动取整差一两档不算错。
    const RED: [i32; 3] = [81, 90, 240];
    const TOLERANCE: i32 = 3;
    let pixel_format = pixel_format(depth);
    let output = tool_confinement::std_command("ffmpeg", &ToolAccess::system_only().with_gpu())
        .args(["-nostdin", "-hide_banner", "-v", "quiet", "-init_hw_device"])
        .arg(format!("vaapi=hw:{}", render_node.display()))
        .args(["-filter_hw_device", "hw", "-f", "lavfi", "-i"])
        .arg(format!("color=red:s={0}x{0}:d=0.04", SIDE * 2))
        .arg("-vf")
        .arg(vaapi_scale_filter(SIDE, SIDE, pixel_format))
        .args(["-frames:v", "1", "-f", "rawvideo", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return false;
    };
    // 每个采样只看高 8 位：p010 是小端，高位在后。
    let codes: Vec<i32> = output
        .stdout
        .chunks_exact(depth.bytes())
        .map(|sample| i32::from(sample[depth.bytes() - 1]))
        .collect();
    let luma = (SIDE * SIDE) as usize;
    codes.len() == luma * 3 / 2
        && codes.iter().enumerate().all(|(at, code)| {
            let expected = match at.checked_sub(luma) {
                None => RED[0],
                Some(at) => RED[1 + at % 2],
            };
            (code - expected).abs() <= TOLERANCE
        })
}

#[cfg(test)]
#[path = "hwaccel_tests.rs"]
mod tests;
