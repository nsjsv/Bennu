//! 预览会话在侧边面板和空格窗口之间换手。内容只有一份：面板正显示着的条目按空格，会话
//! 原样交给窗口；窗口关掉时内容正是面板要显示的，原样还给面板——都不重读。重读的话面板会
//! 先闪一下「加载中」，正在放的音乐也会从头开始，还白读一遍盘。哪些条目算「面板正显示着」
//! 归宿主判断（它知道面板的目标），这里只管换手本身。

use std::path::PathBuf;

use crate::task::Task;
use bennu_ui_types::window::Id;

use super::PreviewLoadSurface;
use crate::commands::preview::load_audio_lyrics_command;
use crate::image_preview_viewport::ImagePreviewViewport;
use crate::preview::{ImagePreviewContent, PreviewContent, PreviewState, PreviewWindowProfile};
use crate::preview_message::PreviewMessage;

/// 窗口按内容开成什么样，和加载时开窗同一套尺寸规则。
enum WindowFit {
    Image {
        width: u32,
        height: u32,
    },
    AnimatedImage {
        width: u32,
        height: u32,
    },
    /// 画面显示出来的宽高；只有声音的没有。
    Video(Option<(u32, u32)>),
    /// 歌词面板里没读（只有窗口画），这里补读；读过的不再读。
    Audio {
        unread_lyrics: Option<(PathBuf, Option<String>)>,
    },
    Regular,
}

impl super::PreviewEngine {
    /// 面板的会话交给空格窗口：按内容开窗、开始播放，补读只有窗口画的（歌词、图片信息；
    /// 波形要看是不是网络挂载，归宿主）。内容还没就绪——加载中，或图片还只是缩略图占位、
    /// 不知道原图多大开不了合适的窗口——时什么都不改，返回 None，由宿主照常重新加载。
    pub fn hand_session_to_window(&mut self) -> Option<Task<PreviewMessage>> {
        let Some(PreviewState::Ready(content)) = &self.preview else {
            return None;
        };
        let fit = match content {
            PreviewContent::Image(ImagePreviewContent::Thumbnail { .. }) => return None,
            PreviewContent::Image(image) => {
                let (width, height) = image.dimensions();
                WindowFit::Image { width, height }
            }
            PreviewContent::AnimatedImage(animated) => WindowFit::AnimatedImage {
                width: animated.width(),
                height: animated.height(),
            },
            PreviewContent::Video { details, .. } => {
                WindowFit::Video(details.probe.video.as_ref().map(|video| {
                    let (width, height) = video.display_size();
                    (width.round() as u32, height.round() as u32)
                }))
            }
            PreviewContent::Audio {
                path,
                details,
                lyrics,
                ..
            } => WindowFit::Audio {
                unread_lyrics: lyrics
                    .is_none()
                    .then(|| (path.clone(), details.probe.embedded_lyrics.clone())),
            },
            _ => WindowFit::Regular,
        };
        self.preview_load_surface = PreviewLoadSurface::StandaloneWindow;
        // 窗口是新的呈现，从适应窗口开始；侧边看到哪就还在哪。
        self.image_viewports.window = ImagePreviewViewport::default();
        let command = match fit {
            WindowFit::Image { width, height } => Task::batch([
                self.fit_image_preview_window(Some((width, height))),
                self.request_image_info(),
            ]),
            WindowFit::AnimatedImage { width, height } => {
                self.open_animated_image_preview_window_for_dimensions(width, height)
            }
            WindowFit::Video(display) => Task::batch([
                match display {
                    Some((width, height)) => self.fit_preview_window_to_video_frame(width, height),
                    None => self.preview_window_presentation_command(PreviewWindowProfile::Video),
                },
                self.play_video_in_window(),
            ]),
            WindowFit::Audio { unread_lyrics } => Task::batch([
                self.preview_window_presentation_command(PreviewWindowProfile::Audio),
                self.play_audio_in_window(),
                unread_lyrics.map_or_else(Task::none, |(path, embedded)| {
                    load_audio_lyrics_command(path, embedded)
                }),
            ]),
            WindowFit::Regular => {
                self.preview_window_presentation_command(PreviewWindowProfile::Regular)
            }
        };
        Some(command)
    }

    /// 关窗口，内容原样还给侧边面板：声音停下（关窗口就该安静，位置留着，面板里按播放接着
    /// 放），窗口自己的状态和关窗口一样复位。
    pub fn hand_session_to_panel(&mut self) -> (Option<Id>, Task<PreviewMessage>) {
        self.preview_load_surface = PreviewLoadSurface::RightDockedPanel;
        self.quiet_audio_for_panel();
        self.quiet_video_for_panel();
        self.dismiss_preview_window()
    }
}

#[cfg(test)]
#[path = "session_handoff_tests.rs"]
mod tests;
