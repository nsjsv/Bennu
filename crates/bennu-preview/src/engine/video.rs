//! 视频预览的播放状态机。画面（帧流订阅）、声音（声卡输出）、进度都跟同一个时钟走：
//! 有声音以声卡为准，没声音按墙钟。暂停只停时钟和声卡，解码那一段不关，继续时不重开；
//! 拖进度条时停掉解码、只解关键帧看个大概，松手才从精确位置重开一段。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::task::Task;
use bennu_localization::tr;
use bennu_ui_types::Size;

use super::media::MEDIA_PLAYBACK_TICK_INTERVAL;
use super::PreviewLoadSurface;
use crate::audio_preview::AudioPreviewRuntime;
use crate::commands::preview::{
    measure_video_display_command, start_video_preview_audio_command, video_still_command,
};
use crate::preview::{
    PreviewContent, PreviewState, PreviewWindowProfile, VideoOpening, VideoPreviewDetails,
    VideoPreviewFrame, VideoPreviewPlayback, VideoPreviewPlaybackStatus, VideoSeekDrag, VideoSound,
    VideoSubtitle,
};
use crate::preview_config::{MediaEndAction, MediaPlaybackSettings};
use crate::preview_loading::PreviewPathKind;
use crate::preview_message::PreviewMessage;
use crate::video_preview::{FramePlan, SeekPrecision, VideoSegment, FALLBACK_DISPLAY};

/// 右侧面板没播时显示哪一帧：和缩略图一样取第 1 秒，跳过开头的黑场。
const STILL_PICTURE_TIME: Duration = Duration::from_secs(1);
/// 交给播放器时，离开头或结尾不到这么远就让播放器从头放：刚开始和快放完的不值得接着放。
const HANDOFF_MARGIN: Duration = Duration::from_secs(1);
/// 单击要等这么久没有第二下才算（第二下就是双击）。
pub(crate) const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(300);

impl super::PreviewEngine {
    /// 视频内容到了：先量屏幕（出帧大小按它定），量好再开始。
    pub(crate) fn open_video_preview(
        &mut self,
        path: &Path,
        details: &VideoPreviewDetails,
    ) -> Task<PreviewMessage> {
        self.clear_video_preview();
        let queued = self.take_queued_media(path);
        let mut playback = VideoPreviewPlayback::ready(
            path.to_path_buf(),
            details.probe.duration,
            !details.probe.audio_tracks.is_empty(),
        );
        // 「播下一个」接上的右侧面板也直接播。
        playback.opening = match (self.preview_load_surface, &queued) {
            (PreviewLoadSurface::RightDockedPanel, None) => VideoOpening::ShowStill,
            _ => VideoOpening::Play,
        };
        self.video_preview = Some(playback);
        // 「播下一个」接着全屏：独立窗口还没开时直接以全屏打开；铺满主窗口的本来就还在全屏（宿主看
        // `keeps_video_fullscreen`，加载下一个的空当不退回去）。
        if let Some(fullscreen) = queued.and_then(|queued| queued.fullscreen) {
            self.video_fullscreen = Some(fullscreen);
        }
        // 独立窗口按画面比例开好，第一帧到了不再跳一下。
        let window = match &details.probe.video {
            Some(video) if self.preview_load_surface == PreviewLoadSurface::StandaloneWindow => {
                let (width, height) = video.display_size();
                self.fit_preview_window_to_video_frame(width.round() as u32, height.round() as u32)
            }
            _ => Task::none(),
        };
        Task::batch([
            window,
            measure_video_display_command(path.to_path_buf()),
            self.choose_default_video_tracks(details),
        ])
    }

    /// 屏幕量好了：独立窗口（含文件选择对话框）一打开就播；右侧面板只显示静止画面，点了才播
    /// （「播下一个」接上的例外，见 `VideoOpening`）。
    pub(crate) fn accept_video_display(
        &mut self,
        path: &Path,
        display: Option<Size<u32>>,
    ) -> Task<PreviewMessage> {
        let Some(video) = self
            .active_video_details(path)
            .and_then(|details| details.probe.video.clone())
        else {
            return Task::none();
        };
        let Some(playback) = self.video_preview_for_path_mut(path) else {
            return Task::none();
        };
        let plan = Arc::new(FramePlan::new(&video, display.unwrap_or(FALLBACK_DISPLAY)));
        playback.plan = Some(Arc::clone(&plan));
        let generation = playback.generation;
        let still_at = match playback.duration {
            Some(duration) if duration < STILL_PICTURE_TIME * 2 => duration / 2,
            _ => STILL_PICTURE_TIME,
        };
        match playback.opening {
            VideoOpening::Play => {
                self.start_video_segment(Duration::ZERO, VideoPreviewPlaybackStatus::Playing)
            }
            VideoOpening::ShowStill => video_still_command(
                path.to_path_buf(),
                plan,
                generation,
                still_at,
                SeekPrecision::Exact,
            ),
        }
    }

    /// 播放键、回车、单击画面。
    pub(crate) fn toggle_video_preview_playback(&mut self) -> Task<PreviewMessage> {
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        let position = playback.position;
        match playback.status {
            VideoPreviewPlaybackStatus::Playing => {
                pause_video(playback);
                Task::none()
            }
            VideoPreviewPlaybackStatus::Paused if playback.segment_start.is_some() => {
                self.resume_video()
            }
            VideoPreviewPlaybackStatus::Finished => {
                self.start_video_segment(Duration::ZERO, VideoPreviewPlaybackStatus::Playing)
            }
            VideoPreviewPlaybackStatus::Ready
            | VideoPreviewPlaybackStatus::Paused
            | VideoPreviewPlaybackStatus::Error => {
                self.start_video_segment(position, VideoPreviewPlaybackStatus::Playing)
            }
        }
    }

    /// 拖进度条：第一下停掉解码和声音，之后每个位置解一张关键帧（同时只解一张）。
    pub(crate) fn seek_video_preview_playback(
        &mut self,
        position_seconds: f32,
    ) -> Task<PreviewMessage> {
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        if playback.seek_drag.is_none() {
            playback.seek_drag = Some(VideoSeekDrag {
                resume_after: playback.status == VideoPreviewPlaybackStatus::Playing,
            });
            pause_video(playback);
            playback.segment_start = None;
            playback.generation += 1;
            playback.still_in_flight = None;
            playback.pending_still = None;
        }
        playback.position = clamp_position(
            Duration::from_secs_f32(position_seconds.max(0.0)),
            playback.duration,
        );
        let position = playback.position;
        if playback.still_in_flight.is_some() {
            playback.pending_still = Some(position);
            return Task::none();
        }
        request_keyframe_still(playback, position)
    }

    /// 松手：从精确位置开一段；按下时在播就接着播，否则停在那一帧。
    pub(crate) fn commit_video_preview_seek(&mut self) -> Task<PreviewMessage> {
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        let Some(drag) = playback.seek_drag.take() else {
            return Task::none();
        };
        let status = if drag.resume_after {
            VideoPreviewPlaybackStatus::Playing
        } else {
            VideoPreviewPlaybackStatus::Paused
        };
        let position = playback.position;
        self.start_video_segment(position, status)
    }

    /// ←/→：直接精确跳，播放状态不变。
    pub(super) fn seek_video_to(&mut self, target: Duration) -> Task<PreviewMessage> {
        let Some(playback) = self.video_preview.as_ref() else {
            return Task::none();
        };
        let status = if playback.status == VideoPreviewPlaybackStatus::Playing {
            VideoPreviewPlaybackStatus::Playing
        } else {
            VideoPreviewPlaybackStatus::Paused
        };
        let target = clamp_position(target, playback.duration);
        self.start_video_segment(target, status)
    }

    pub(crate) fn accept_video_preview_frame(
        &mut self,
        frame: VideoPreviewFrame,
    ) -> Task<PreviewMessage> {
        let Some(playback) = self.active_video_preview_mut(&frame.path, frame.generation) else {
            return Task::none();
        };
        // 进度和画面一起换，一次画完：分开的话进度自己的那次重画会把下一帧挤晚。
        if playback.status == VideoPreviewPlaybackStatus::Playing {
            playback.position = clamp_position(frame.position, playback.duration);
        }
        self.show_video_picture(frame)
    }

    pub(crate) fn accept_video_preview_still(
        &mut self,
        frame: VideoPreviewFrame,
    ) -> Task<PreviewMessage> {
        let Some(playback) = self.active_video_preview_mut(&frame.path, frame.generation) else {
            return Task::none();
        };
        let next = finish_still(playback, frame.position);
        Task::batch([self.show_video_picture(frame), next])
    }

    pub(crate) fn accept_video_preview_still_error(
        &mut self,
        path: &Path,
        generation: u64,
        position: Duration,
        error: String,
    ) -> Task<PreviewMessage> {
        let Some(playback) = self.active_video_preview_mut(path, generation) else {
            return Task::none();
        };
        let next = finish_still(playback, position);
        playback.error = Some(error);
        next
    }

    pub(crate) fn accept_video_preview_audio_started(
        &mut self,
        path: &Path,
        generation: u64,
        outcome: Result<AudioPreviewRuntime, String>,
    ) -> Task<PreviewMessage> {
        let settings = self.media_settings;
        let Some(playback) = self.video_preview_for_path_mut(path) else {
            if let Ok(runtime) = outcome {
                runtime.pause();
            }
            return Task::none();
        };
        match outcome {
            Ok(runtime) => {
                runtime.set_volume(settings.volume);
                // 起声音期间换过倍速一定开过新的一段（代数变），下面的重开就按新倍速。
                runtime.set_speed(settings.speed);
                // 起声音期间换过音轨或跳转过：换到现在的音轨、从现在这段的位置放。
                let resync = if runtime.track() != playback.audio_track {
                    runtime.switch_track(playback.audio_track, playback.clock.position())
                } else if generation != playback.generation {
                    runtime.seek_to(playback.clock.position())
                } else {
                    Ok(())
                };
                if let Err(error) = resync {
                    playback.error = Some(tr!("Audio unavailable: %1", error));
                }
                if playback.status != VideoPreviewPlaybackStatus::Playing {
                    runtime.pause();
                }
                playback.clock.follow_audio(runtime.exchange());
                playback.sound = VideoSound::Running(runtime);
            }
            Err(error) => {
                playback.clock.follow_wall();
                playback.sound = VideoSound::Failed;
                playback.error = Some(tr!("Audio unavailable: %1", error));
            }
        }
        Task::none()
    }

    /// 播放中的刷新节拍：一帧停得比一拍还久的（幻灯片那样的）进度从时钟取，别的跟着画面走；声音坏了或先
    /// 放完了，时钟改按墙钟，画面接着走。
    pub(crate) fn update_video_preview_playback(&mut self) -> Task<PreviewMessage> {
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        if playback.status != VideoPreviewPlaybackStatus::Playing {
            return Task::none();
        }
        let now = clamp_position(playback.clock.position(), playback.duration);
        if now > playback.position + MEDIA_PLAYBACK_TICK_INTERVAL {
            playback.position = now;
        }
        if let VideoSound::Running(runtime) = &playback.sound {
            if let Some(failure) = runtime.take_failure() {
                playback.error = Some(tr!("Audio unavailable: %1", failure));
                playback.clock.follow_wall();
                playback.sound = VideoSound::Failed;
            } else if runtime.is_finished() {
                playback.clock.follow_wall();
            }
        }
        Task::none()
    }

    /// 放完：按「播完怎么办」（和音频共用）停下、从头再放，或交宿主找下一个视频。
    pub(crate) fn accept_video_preview_finished(
        &mut self,
        path: &Path,
        generation: u64,
    ) -> Task<PreviewMessage> {
        let end_action = self.media_settings.end_action;
        let Some(playback) = self.active_video_preview_mut(path, generation) else {
            return Task::none();
        };
        if end_action == MediaEndAction::Repeat {
            return self.start_video_segment(Duration::ZERO, VideoPreviewPlaybackStatus::Playing);
        }
        pause_video(playback);
        playback.status = VideoPreviewPlaybackStatus::Finished;
        playback.segment_start = None;
        playback.position = playback.duration.unwrap_or(playback.position);
        if end_action == MediaEndAction::Next {
            return Task::done(PreviewMessage::MediaNextRequested(
                path.to_path_buf(),
                PreviewPathKind::Video,
            ));
        }
        Task::none()
    }

    pub(crate) fn accept_video_preview_error(
        &mut self,
        path: &Path,
        generation: u64,
        error: String,
    ) -> Task<PreviewMessage> {
        let Some(playback) = self.active_video_preview_mut(path, generation) else {
            return Task::none();
        };
        pause_video(playback);
        playback.status = VideoPreviewPlaybackStatus::Error;
        playback.segment_start = None;
        playback.error = Some(error.clone());
        if self.active_video_details(path).is_some() {
            self.preview = Some(PreviewState::Error(error));
            if self.preview_load_surface == PreviewLoadSurface::StandaloneWindow {
                return self.ensure_preview_window_for_standalone_load(PreviewWindowProfile::Video);
            }
        }
        Task::none()
    }

    /// 在画面上按了一下：已经有一下在等判定就是双击（不切播放），否则等一会儿再算单击。
    pub(crate) fn video_surface_pressed(&mut self) -> Task<PreviewMessage> {
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        if playback.pending_click.take().is_some() {
            return self.toggle_video_fullscreen();
        }
        playback.clicks += 1;
        let click = playback.clicks;
        playback.pending_click = Some(click);
        Task::perform(tokio::time::sleep(DOUBLE_CLICK_WINDOW), move |()| {
            PreviewMessage::VideoPreviewClickSettled(click)
        })
    }

    pub(crate) fn video_click_settled(&mut self, click: u64) -> Task<PreviewMessage> {
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        if playback.pending_click != Some(click) {
            return Task::none();
        }
        playback.pending_click = None;
        self.toggle_video_preview_playback()
    }

    /// 帧流订阅：有一段解码就挂着（暂停时也挂着，不重开 ffmpeg）。
    pub fn active_video_preview_stream(&self) -> Option<VideoSegment> {
        let playback = self.video_preview.as_ref()?;
        self.active_video_details(&playback.path)?;
        Some(VideoSegment {
            path: playback.path.clone(),
            plan: Arc::clone(playback.plan.as_ref()?),
            clock: Arc::clone(&playback.clock),
            generation: playback.generation,
            start: playback.segment_start?,
            subtitle: match &playback.subtitle {
                VideoSubtitle::Showing { burn, .. } => Some(Arc::clone(burn)),
                VideoSubtitle::Off | VideoSubtitle::Preparing { .. } => None,
            },
            speed: self.media_settings.speed,
        })
    }

    /// 进度刷新节拍只在播放中挂。
    pub fn video_preview_is_active(&self) -> bool {
        self.video_preview.as_ref().is_some_and(|playback| {
            playback.status == VideoPreviewPlaybackStatus::Playing
                && self.active_video_details(&playback.path).is_some()
        })
    }

    /// 会话从窗口还给侧边面板：在放的停在当前这一帧（面板里按播放接着放）；屏幕还没量好、
    /// 量好就要开播的改回只显示静止画面。
    pub(super) fn quiet_video_for_panel(&mut self) {
        let Some(playback) = self.video_preview.as_mut() else {
            return;
        };
        playback.opening = VideoOpening::ShowStill;
        pause_video(playback);
    }

    /// 宿主要用别的程序打开 `path`：正在预览的就是它时先停下（不然预览和播放器两个声音），
    /// 离开头、结尾都超过 `HANDOFF_MARGIN` 时交出停下的位置，让播放器接着放。
    pub fn hand_video_to_player(&mut self, path: &Path) -> Option<Duration> {
        let playback = self.video_preview_for_path_mut(path)?;
        pause_video(playback);
        let position = playback.position;
        let inside = position > HANDOFF_MARGIN
            && playback
                .duration
                .is_none_or(|duration| position + HANDOFF_MARGIN < duration);
        inside.then_some(position)
    }

    /// 会话从侧边面板交给窗口：窗口一打开就播（和加载时一样），面板里已经在放的接着放；
    /// 屏幕还没量好的，量好就播。
    pub(super) fn play_video_in_window(&mut self) -> Task<PreviewMessage> {
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        playback.opening = VideoOpening::Play;
        if playback.plan.is_none() || playback.status == VideoPreviewPlaybackStatus::Playing {
            return Task::none();
        }
        self.toggle_video_preview_playback()
    }

    pub(crate) fn clear_video_preview(&mut self) {
        if let Some(playback) = self.video_preview.take() {
            if let Some(runtime) = playback.audio_runtime() {
                runtime.pause();
            }
        }
    }

    /// 从 `position` 开一段新的解码，`status` 是开好之后的状态（播放或停在那一帧）。
    /// 倍速只在这里交给时钟和声卡：画面、声音、出帧帧率总是同一个倍速。
    pub(super) fn start_video_segment(
        &mut self,
        position: Duration,
        status: VideoPreviewPlaybackStatus,
    ) -> Task<PreviewMessage> {
        let MediaPlaybackSettings { volume, speed, .. } = self.media_settings;
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        if playback.plan.is_none() {
            return Task::none();
        }
        playback.generation += 1;
        playback.segment_start = Some(position);
        playback.position = position;
        playback.status = status;
        playback.seek_drag = None;
        playback.still_in_flight = None;
        playback.pending_still = None;
        playback.error = None;
        playback.clock.pause();
        playback.clock.seek(position);
        playback.clock.set_speed(speed);
        if let VideoSound::Running(runtime) = &playback.sound {
            // 先放完了改按墙钟的，跳回来要重新跟声音。
            playback.clock.follow_audio(runtime.exchange());
            runtime.set_volume(volume);
            runtime.set_speed(speed);
            if let Err(error) = runtime.seek_to(position) {
                playback.error = Some(tr!("Audio unavailable: %1", error));
            }
            runtime.pause();
        }
        if status == VideoPreviewPlaybackStatus::Playing {
            return self.resume_video();
        }
        Task::none()
    }

    /// 接着当前这段放：时钟和声卡继续，第一次播还要把声音起起来。
    fn resume_video(&mut self) -> Task<PreviewMessage> {
        let speed = self.media_settings.speed;
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        playback.status = VideoPreviewPlaybackStatus::Playing;
        playback.clock.resume();
        match &playback.sound {
            VideoSound::Running(runtime) => {
                runtime.play();
                Task::none()
            }
            VideoSound::NotStarted => {
                playback.sound = VideoSound::Starting;
                start_video_preview_audio_command(
                    playback.path.clone(),
                    playback.generation,
                    playback.audio_track,
                    playback.clock.position(),
                    speed,
                )
            }
            VideoSound::Silent | VideoSound::Starting | VideoSound::Failed => Task::none(),
        }
    }

    /// 换上新的一帧（窗口在打开时已按画面比例定好）。
    fn show_video_picture(&mut self, frame: VideoPreviewFrame) -> Task<PreviewMessage> {
        if let Some(PreviewState::Ready(PreviewContent::Video {
            path,
            frame: current,
            ..
        })) = &mut self.preview
        {
            if *path == frame.path {
                *current = Some(frame.picture);
            }
        }
        Task::none()
    }

    pub(super) fn active_video_details(&self, path: &Path) -> Option<&VideoPreviewDetails> {
        match &self.preview {
            Some(PreviewState::Ready(PreviewContent::Video {
                path: preview_path,
                details,
                ..
            })) if preview_path == path => Some(details),
            _ => None,
        }
    }

    fn active_video_preview_mut(
        &mut self,
        path: &Path,
        generation: u64,
    ) -> Option<&mut VideoPreviewPlayback> {
        self.video_preview
            .as_mut()
            .filter(|playback| playback.path == path && playback.generation == generation)
    }

    fn video_preview_for_path_mut(&mut self, path: &Path) -> Option<&mut VideoPreviewPlayback> {
        self.video_preview
            .as_mut()
            .filter(|playback| playback.path == path)
    }
}

/// 停时钟和声卡；解码那一段留着（帧流停在等时钟上，ffmpeg 被管道背压挂起）。
fn pause_video(playback: &mut VideoPreviewPlayback) {
    playback.clock.pause();
    playback.position = clamp_position(playback.clock.position(), playback.duration);
    if let Some(runtime) = playback.audio_runtime() {
        runtime.pause();
    }
    if playback.status == VideoPreviewPlaybackStatus::Playing {
        playback.status = VideoPreviewPlaybackStatus::Paused;
    }
}

fn request_keyframe_still(
    playback: &mut VideoPreviewPlayback,
    position: Duration,
) -> Task<PreviewMessage> {
    let Some(plan) = playback.plan.clone() else {
        return Task::none();
    };
    playback.still_in_flight = Some(position);
    video_still_command(
        playback.path.clone(),
        plan,
        playback.generation,
        position,
        SeekPrecision::Keyframe,
    )
}

/// 一张关键帧解完：拖动中又换了位置就接着解最新的那个。
fn finish_still(playback: &mut VideoPreviewPlayback, position: Duration) -> Task<PreviewMessage> {
    if playback.still_in_flight != Some(position) {
        return Task::none();
    }
    playback.still_in_flight = None;
    match playback.pending_still.take() {
        Some(next) if next != position => request_keyframe_still(playback, next),
        _ => Task::none(),
    }
}

fn clamp_position(position: Duration, duration: Option<Duration>) -> Duration {
    match duration {
        Some(duration) => position.min(duration),
        None => position,
    }
}

#[cfg(test)]
#[path = "video_tests.rs"]
mod tests;
