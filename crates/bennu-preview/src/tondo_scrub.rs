//! 视频进度条上指针那里浮出来的一块：那一刻的画面和时间。画面在指针第一次来到进度条上时才开始在后台做，还没做好的
//! 只写时间。

use std::time::Duration;

use bennu_localization::format_duration;
use tondo_ui::{column, container, image, text, Align, Corner, Element, Slider, TextSize, Tone};

use crate::preview::VideoPreviewPlayback;
use crate::preview_message::PreviewMessage;
use crate::tondo_panel::PreviewHost;

const PADDING: f32 = 6.0;

/// 给取值是秒的进度条加上。
pub(crate) fn with_pictures<H: PreviewHost>(
    progress: Slider<H>,
    playback: Option<&VideoPreviewPlayback>,
) -> Slider<H> {
    let pictures = playback
        .and_then(|playback| playback.storyboard.as_ref())
        .map(|storyboard| storyboard.pictures().clone());
    progress
        .on_enter(|host: &mut H| host.dispatch_preview(PreviewMessage::VideoStoryboardWanted))
        .hint(move |host: &H, seconds| {
            let moment = Duration::from_secs_f64(seconds);
            let time = text(format_duration(moment)).size(TextSize::Caption);
            let picture = pictures.as_ref().and_then(|pictures| {
                let picture = host.picture(pictures.picture_at(moment)?)?;
                let size = pictures.cell_size;
                Some(
                    image(picture)
                        .width(size.width)
                        .height(size.height)
                        .corner(Corner::Inner),
                )
            });
            let content: Element<H> = match picture {
                Some(picture) => column![picture, time].gap(4.0).align(Align::Center).into(),
                None => time.into(),
            };
            container(content)
                .padding(PADDING)
                .background(Tone::Popover)
                .corner(Corner::Popover)
                .into()
        })
}
