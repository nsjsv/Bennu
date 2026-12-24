//! 视频全屏。独立预览窗口（含文件选择对话框）是窗口自己切全屏；右侧面板的视频是主窗口
//! 切全屏、只显示这个视频（同一个播放会话，退出时接着原来的状态，不用另开窗口搬状态）。
//! 主窗口归宿主：引擎只记「要全屏」，宿主按它切窗口模式、换视图。
//!
//! 全屏时鼠标停 [`FULLSCREEN_IDLE`] 连同控制条一起藏起来，由画面上那层浮出来的条自己计时。

use std::time::Duration;

use crate::task::Task;

use super::PreviewLoadSurface;
use crate::preview_message::PreviewMessage;
use crate::text_preview_viewer::focus_preview_keyboard;

/// 全屏时鼠标不动多久藏控件和鼠标。
pub(crate) const FULLSCREEN_IDLE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoFullscreen {
    PreviewWindow,
    /// 右侧面板的视频铺满主窗口；宿主据此切主窗口模式和视图。
    MainWindow,
}

impl super::PreviewEngine {
    /// F 键、双击画面。
    pub(crate) fn toggle_video_fullscreen(&mut self) -> Task<PreviewMessage> {
        if self.video_fullscreen.is_some() {
            return self.leave_video_fullscreen();
        }
        if self.video_preview.is_none() {
            return Task::none();
        }
        match self.preview_load_surface {
            PreviewLoadSurface::StandaloneWindow => {
                if self.preview_window.is_none() {
                    return Task::none();
                }
                self.video_fullscreen = Some(VideoFullscreen::PreviewWindow);
                Task::none()
            }
            PreviewLoadSurface::RightDockedPanel => {
                self.video_fullscreen = Some(VideoFullscreen::MainWindow);
                // 视图整个换了，按键壳要重新聚焦，F/方向键才接着归视频。
                focus_preview_keyboard()
            }
        }
    }

    /// F、Esc、双击退出全屏；没在全屏时什么都不做（宿主的 Esc 照常关窗口）。
    pub fn leave_video_fullscreen(&mut self) -> Task<PreviewMessage> {
        let Some(fullscreen) = self.video_fullscreen.take() else {
            return Task::none();
        };
        match fullscreen {
            VideoFullscreen::PreviewWindow => Task::none(),
            VideoFullscreen::MainWindow => focus_preview_keyboard(),
        }
    }
}

#[cfg(test)]
#[path = "video_fullscreen_tests.rs"]
mod tests;
