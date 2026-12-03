//! 进度条缩略图（做法见 `video_preview::storyboard`）：指针第一次指到进度条时开始在后台做，
//! 做好一格收一格。窗口和侧边共用一份播放状态，也就共用这一份缩略图。

use std::path::Path;
use std::sync::Arc;

use iced::widget::image;
use iced::Task;

use crate::preview_message::PreviewMessage;
use crate::video_preview::{
    storyboard_cell_size, storyboard_cells, StoryboardSheet, VideoStoryboard, CELL_LONG_EDGE,
};

impl super::PreviewEngine {
    /// 每个视频只做一次。屏幕还没量好（出帧方式没定）时不做，下次指上去再说；时长未知或太短的
    /// 视频不做。
    pub(crate) fn start_video_storyboard(&mut self) -> Task<PreviewMessage> {
        let display_scale = self.display_scale();
        let Some(playback) = self.video_preview.as_mut() else {
            return Task::none();
        };
        if playback.storyboard.is_some() {
            return Task::none();
        }
        let (Some(plan), Some(sheet)) = (
            playback.plan.as_ref(),
            playback.duration.and_then(StoryboardSheet::for_duration),
        ) else {
            return Task::none();
        };
        let cell_plan = plan.thumbnail((CELL_LONG_EDGE * display_scale).round() as u32);
        let cell_size = storyboard_cell_size(&cell_plan);
        let path = playback.path.clone();
        let cells = storyboard_cells(path.clone(), Arc::new(cell_plan), sheet);
        let (task, work) = Task::run(cells, move |(index, picture)| {
            PreviewMessage::VideoStoryboardCellLoaded(path.clone(), index, picture)
        })
        .abortable();
        playback.storyboard = Some(VideoStoryboard::new(sheet, cell_size, work.abort_on_drop()));
        task
    }

    pub(crate) fn accept_video_storyboard_cell(
        &mut self,
        path: &Path,
        index: u32,
        picture: image::Handle,
    ) -> Task<PreviewMessage> {
        if let Some(storyboard) = self
            .video_preview
            .as_mut()
            .filter(|playback| playback.path == path)
            .and_then(|playback| playback.storyboard.as_mut())
        {
            storyboard.accept_cell(index, picture);
        }
        Task::none()
    }
}

#[cfg(test)]
#[path = "video_storyboard_tests.rs"]
mod tests;
