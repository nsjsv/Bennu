//! 每一帧在片子里的哪一刻：可变帧率（手机录的、录屏）、画面比声音晚开始的，按「第几帧 ÷ 帧率」算都不对，得用片源自己的
//! 时间。原样帧从 stdout 出来不带时间，就让滤镜把它写到 stderr，一帧一行，次序和画面一样。

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::task::JoinHandle;

/// ffmpeg 出错时只留 stderr 末尾这么多字节。
const STDERR_TAIL_BYTES: usize = 16 * 1024;
/// 写时间的滤镜只写带这个标记的帧，所以先给每帧都贴上。
const MARK: &str = "bennu";

/// 滤镜：把经过的每一帧的时间写到 stderr，单位微秒。`direct` 是写一行就出来一行，不攒着。
pub(super) fn filter() -> String {
    format!(
        "settb=AVTB,metadata=mode=add:key={MARK}:value=1,\
         metadata=mode=print:key={MARK}:file='pipe\\:2':direct=1"
    )
}

/// stderr 分成两样：每帧的时间（片源没写时间的那一帧是 `None`），和 ffmpeg 自己的报错（只留末尾）。一直读着，管道不会写满
/// 把它卡死。
pub(super) fn split_from_errors<R>(
    stderr: R,
) -> (UnboundedReceiver<Option<Duration>>, JoinHandle<Vec<u8>>)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let (sender, times) = unbounded_channel();
    let errors = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).split(b'\n');
        let mut errors = Vec::new();
        while let Ok(Some(line)) = lines.next_segment().await {
            if let Some(numbers) = line.strip_prefix(b"frame:") {
                // 这一段已经不要了：没人收，ffmpeg 马上会被杀掉。
                let _ = sender.send(time_in(&String::from_utf8_lossy(numbers)));
            } else if !line.starts_with(MARK.as_bytes()) {
                errors.extend(line);
                errors.push(b'\n');
                let keep_from = errors.len().saturating_sub(STDERR_TAIL_BYTES);
                errors.drain(..keep_from);
            }
        }
        errors
    });
    (times, errors)
}

/// `0    pts:33000   pts_time:0.033` 里的 `pts`。
fn time_in(numbers: &str) -> Option<Duration> {
    let micros = numbers
        .split_whitespace()
        .find_map(|word| word.strip_prefix("pts:"))?;
    micros.parse().ok().map(Duration::from_micros)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frame_times_and_error_messages_are_told_apart() {
        let stderr = "frame:0    pts:0       pts_time:0\nbennu=1\n\
                      [h264] error while decoding MB 3 4\n\
                      frame:1    pts:33000   pts_time:0.033\nbennu=1\n\
                      frame:2    pts:NOPTS   pts_time:NOPTS\nbennu=1\n";
        let (mut times, errors) = split_from_errors(stderr.as_bytes());
        let errors = errors.await.expect("task");
        assert_eq!(errors, b"[h264] error while decoding MB 3 4\n");
        let mut got = Vec::new();
        while let Some(time) = times.recv().await {
            got.push(time);
        }
        let millis = |millis| Some(Duration::from_millis(millis));
        assert_eq!(got, [millis(0), millis(33), None]);
    }
}
