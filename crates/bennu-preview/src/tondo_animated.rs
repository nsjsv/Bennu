//! 动图：停靠栏里只有画面；预览窗口里四周是黑的，底下浮一条进度条，拖着找到哪一刻、松手从那里接着放。

use std::time::Duration;

use bennu_localization::{format_duration, tr};
use tondo_ui::{
    container, fill, fitted, hover_overlay, image, layers, row, slider, text, Align, Element,
    TextSize, Tone,
};

use crate::animated_image_preview::AnimatedImagePreview;
use crate::preview_message::PreviewMessage;
use crate::tondo_media::resting_progress;
use crate::tondo_panel::{floating_bar, PreviewHost};

/// 进度条那一条最宽多宽。
const BAR_MAX_WIDTH: f32 = 480.0;

/// 当前帧叠在上一帧上（新帧的像素还没换成能画的图时露着上一帧，换帧不闪），等比放进面板、正中。帧由状态机按时间换。
pub(crate) fn animated_frames<H: PreviewHost>(
    host: &H,
    preview: &AnimatedImagePreview,
) -> Element<H> {
    let previous = preview
        .previous_frame_handle()
        .and_then(|handle| host.picture(handle));
    let current = host.picture(preview.current_frame_handle());
    let frames = previous
        .into_iter()
        .chain(current)
        .map(|frame| image(frame).width(fill()).height(fill()).into())
        .collect();
    fitted(
        layers(frames),
        preview.width() as f32,
        preview.height() as f32,
    )
    .into()
}

/// 只有一帧的、不知道一共多长的没有进度条。
pub(crate) fn animated_window<H: PreviewHost>(
    host: &H,
    preview: &AnimatedImagePreview,
) -> Element<H> {
    let screen = container(animated_frames(host, preview))
        .background(Tone::Backstage)
        .width(fill())
        .height(fill());
    let Some(duration) = preview.playback_duration() else {
        return screen.into();
    };
    let position = preview.playback_position();
    let progress = slider(0.0..=duration.as_secs_f64(), position.as_secs_f64())
        .on_change(|host: &mut H, seconds| {
            host.dispatch_preview(PreviewMessage::AnimatedImageSeekRequested(seconds as f32))
        })
        .on_release(|host: &mut H| {
            host.dispatch_preview(PreviewMessage::AnimatedImageSeekCommitted)
        });
    let bar = floating_bar(
        row![
            container(progress)
                .width(fill())
                .named(tr!("Playback Position")),
            text(position_label(position, duration)).size(TextSize::Caption),
        ]
        .gap(10.0)
        .align(Align::Center)
        .width(fill()),
    )
    .width(fill())
    .max_width(BAR_MAX_WIDTH);
    hover_overlay(screen, bar)
        .keep(preview.is_seeking())
        .resting(resting_progress(position, Some(duration)))
        .into()
}

fn position_label(position: Duration, duration: Duration) -> String {
    format!(
        "{} / {}",
        format_duration(position),
        format_duration(duration)
    )
}
