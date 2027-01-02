use crate::task::Task;
use bennu_ui_types::mouse;

use super::FileBrowser;
use crate::config::ViewDensityLevel;
use crate::model::{BrowserViewMode, Message};

impl FileBrowser {
    /// 浏览内容区的 Ctrl+滚轮：每个非零事件走一档密度，边界档位静默保持；立即走用户偏好保存队列。
    pub(super) fn handle_view_density_wheel(
        &mut self,
        view_mode: BrowserViewMode,
        delta: mouse::ScrollDelta,
    ) -> Task<Message> {
        let Some(step) = view_density_step_from_wheel(delta) else {
            return Task::none();
        };
        self.change_view_density(view_mode, |current| current.step(step))
    }

    /// Ctrl+= / Ctrl+- / Ctrl+0：调活动标签页当前视图的档位，和 Ctrl+滚轮是同一组档位。
    pub(super) fn change_active_view_density(
        &mut self,
        next: impl FnOnce(ViewDensityLevel) -> ViewDensityLevel,
    ) -> Task<Message> {
        self.change_view_density(self.tab().view_mode(), next)
    }

    /// 每种视图各记各的档位。
    fn change_view_density(
        &mut self,
        view_mode: BrowserViewMode,
        next: impl FnOnce(ViewDensityLevel) -> ViewDensityLevel,
    ) -> Task<Message> {
        let config = &mut self.user_config;
        let density = match view_mode {
            BrowserViewMode::Columns => &mut config.columns_view_density,
            BrowserViewMode::List => &mut config.list_view_density,
            BrowserViewMode::Icons => &mut config.icons_view_density,
            BrowserViewMode::Compact => &mut config.compact_view_density,
            BrowserViewMode::Tiles => &mut config.tiles_view_density,
            BrowserViewMode::Content => &mut config.content_view_density,
            // 大图占满给它的地方，小图一样大：没有疏密可调。
            BrowserViewMode::Gallery => return Task::none(),
        };
        let changed = next(*density);
        if changed == *density {
            return Task::none();
        }
        *density = changed;
        // 换档改变可见范围，重新调度可见缩略图。
        self.clamp_visible_pane_viewports();
        Task::batch([
            self.persist_user_preferences_command(),
            self.schedule_thumbnail_refresh(),
        ])
    }
}

// 优先竖轴，竖轴为零时回退横轴；正方向放大，负方向缩小，零增量不移动档位。
fn view_density_step_from_wheel(
    delta: mouse::ScrollDelta,
) -> Option<crate::config::ViewDensityStep> {
    let primary_delta = match delta {
        mouse::ScrollDelta::Lines { x, y } | mouse::ScrollDelta::Pixels { x, y } => {
            if y.abs() > f32::EPSILON {
                y
            } else {
                x
            }
        }
    };
    if primary_delta > f32::EPSILON {
        Some(crate::config::ViewDensityStep::Increase)
    } else if primary_delta < -f32::EPSILON {
        Some(crate::config::ViewDensityStep::Decrease)
    } else {
        None
    }
}

#[cfg(test)]
#[path = "view_density_tests.rs"]
mod tests;
