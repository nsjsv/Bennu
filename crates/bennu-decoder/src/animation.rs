//! 动图（GIF、WebP、APNG）：认格式、看是不是动图、扫帧时长、逐帧解码。

pub mod container;

use std::time::Duration;

use sandboxed_decoding::protocol::{AnimationTiming, FrameInfo, PixelSize};

use crate::source::Source;
use container::{chunk_frame_delays, open_frames, AnimationContainer, FRAME_DELAY_SCAN_LIMIT};

const MIN_FRAME_DELAY: Duration = Duration::from_millis(10);
/// 一帧最多这么大（主程序按同一个数先拦一道，给用户看原因）。
pub const MAX_FRAME_BYTES: usize = 128 << 20;

#[derive(Debug, thiserror::Error)]
pub enum AnimationError {
    #[error("this file is not a GIF, WebP or PNG animation")]
    NotAnimation,
    #[error("the animation has no frames")]
    NoFrames,
    #[error("animation frames are too large")]
    TooLarge,
    #[error("could not decode animated image frames: {0}")]
    Decode(String),
}

/// 画布、时长、是不是动图：GIF 扫帧头，WebP、APNG 扫块表，都不解像素。
pub fn timing(source: &Source) -> Result<AnimationTiming, AnimationError> {
    let container = AnimationContainer::sniff(source).ok_or(AnimationError::NotAnimation)?;
    let ((width, height), _) = open_frames(source).map_err(AnimationError::Decode)?;
    let canvas = checked_canvas(width, height)?;
    let delays = match container {
        AnimationContainer::Gif => gif_frame_delays(source)?,
        container => chunk_frame_delays(source, container)
            .map_err(|error| AnimationError::Decode(error.to_string()))?,
    };
    Ok(match delays {
        None => AnimationTiming {
            canvas,
            duration_ms: None,
            animated: true,
        },
        Some(delays) if delays.len() > 1 => AnimationTiming {
            canvas,
            duration_ms: Some(
                delays
                    .into_iter()
                    .map(normalized)
                    .sum::<Duration>()
                    .as_millis() as u64,
            ),
            animated: true,
        },
        Some(delays) if delays.is_empty() => return Err(AnimationError::NoFrames),
        Some(_) => AnimationTiming {
            canvas,
            duration_ms: None,
            animated: false,
        },
    })
}

/// 从 `start` 起逐帧解（帧已合成到画布上），每帧交给 `emit`；`emit` 返回 false 就停。`start` 超过
/// 结尾时从头来。
pub fn frames(
    source: &Source,
    start: Duration,
    mut emit: impl FnMut(FrameInfo, &[u8]) -> bool,
) -> Result<(), AnimationError> {
    let ((width, height), decoded) = open_frames(source).map_err(AnimationError::Decode)?;
    checked_canvas(width, height)?;
    let mut position = Duration::ZERO;
    let mut emitted = false;
    for frame in decoded {
        let frame = frame.map_err(|error| AnimationError::Decode(error.to_string()))?;
        let delay = normalized(frame_delay(frame.delay()));
        let frame_position = position;
        position += delay;
        if frame_position < start {
            continue;
        }
        let buffer = frame.into_buffer();
        let pixels = checked_canvas(buffer.width(), buffer.height())?;
        let info = FrameInfo {
            position_us: frame_position.as_micros() as u64,
            delay_us: delay.as_micros() as u64,
            pixels,
        };
        emitted = true;
        if !emit(info, buffer.as_raw()) {
            return Ok(());
        }
    }
    if !emitted && start > Duration::ZERO {
        return frames(source, Duration::ZERO, emit);
    }
    if !emitted {
        return Err(AnimationError::NoFrames);
    }
    Ok(())
}

fn checked_canvas(width: u32, height: u32) -> Result<PixelSize, AnimationError> {
    let size = PixelSize { width, height };
    match size.rgba_bytes() {
        Some(bytes) if bytes > 0 && bytes <= MAX_FRAME_BYTES => Ok(size),
        _ => Err(AnimationError::TooLarge),
    }
}

fn gif_frame_delays(source: &Source) -> Result<Option<Vec<Duration>>, AnimationError> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    options.skip_frame_decoding(true);
    let mut decoder = options
        .read_info(source.buffered())
        .map_err(|error| AnimationError::Decode(error.to_string()))?;
    let mut delays = Vec::new();
    while let Some(frame) = decoder
        .read_next_frame()
        .map_err(|error| AnimationError::Decode(error.to_string()))?
    {
        if delays.len() >= FRAME_DELAY_SCAN_LIMIT {
            return Ok(None);
        }
        delays.push(Duration::from_millis(u64::from(frame.delay) * 10));
    }
    Ok(Some(delays))
}

fn frame_delay(delay: image::Delay) -> Duration {
    let (numerator, denominator) = delay.numer_denom_ms();
    Duration::from_nanos(
        (u128::from(numerator) * 1_000_000 / u128::from(denominator.max(1))) as u64,
    )
}

fn normalized(delay: Duration) -> Duration {
    delay.max(MIN_FRAME_DELAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Source {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/animation")
            .join(name);
        Source::open_path(&path).unwrap()
    }

    #[test]
    fn timing_and_frames_of_real_animations() {
        for name in ["five-frames.webp", "five-frames.png"] {
            let source = fixture(name);
            let timing = timing(&source).unwrap();
            assert_eq!(
                timing.canvas,
                PixelSize {
                    width: 64,
                    height: 48
                },
                "{name}"
            );
            assert_eq!(timing.duration_ms, Some(1000), "{name}");
            assert!(timing.animated, "{name}");

            let mut positions = Vec::new();
            frames(&source, Duration::ZERO, |info, pixels| {
                assert_eq!(pixels.len(), 64 * 48 * 4);
                positions.push(info.position_us);
                true
            })
            .unwrap();
            assert_eq!(
                positions,
                vec![0, 200_000, 400_000, 600_000, 800_000],
                "{name}"
            );
        }
    }

    #[test]
    fn zero_frame_delays_are_clamped() {
        assert_eq!(
            normalized(frame_delay(image::Delay::from_numer_denom_ms(0, 1))),
            MIN_FRAME_DELAY
        );
    }

    #[test]
    fn frames_start_at_the_asked_position_and_wrap_past_the_end() {
        let source = fixture("five-frames.png");
        let mut first = None;
        frames(&source, Duration::from_millis(500), |info, _| {
            first = Some(info.position_us);
            false
        })
        .unwrap();
        assert_eq!(first, Some(600_000));

        let mut first = None;
        frames(&source, Duration::from_secs(10), |info, _| {
            first = Some(info.position_us);
            false
        })
        .unwrap();
        assert_eq!(first, Some(0));
    }
}
