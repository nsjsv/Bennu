use crate::task::Task;
use bennu_ui_types::mouse;

use super::FileBrowser;
use crate::config::ViewDensityLevel;
use crate::model::{BrowserViewMode, Message, ScrollbarRegion};

impl FileBrowser {
    /// 浏览内容区的 Ctrl+滚轮：每个非零事件走一档密度，边界档位静默保持；立即走用户偏好保存队列。
    pub(super) fn handle_view_density_wheel(
        &mut self,
        region: ScrollbarRegion,
        delta: mouse::ScrollDelta,
    ) -> Task<Message> {
        let target = view_density_target(&region);
        let Some(step) = view_density_step_from_wheel(delta) else {
            return Task::none();
        };
        self.change_view_density(target, |current| current.step(step))
    }

    /// Ctrl+= / Ctrl+- / Ctrl+0：调活动标签页当前视图的档位，和 Ctrl+滚轮是同一组档位。
    pub(super) fn change_active_view_density(
        &mut self,
        next: impl FnOnce(ViewDensityLevel) -> ViewDensityLevel,
    ) -> Task<Message> {
        let target = match self.tab().view_mode() {
            BrowserViewMode::Columns => ViewDensityTarget::Columns,
            BrowserViewMode::List => ViewDensityTarget::List,
            BrowserViewMode::Icons => ViewDensityTarget::Icons,
            // 大图占满给它的地方，小图一样大：没有疏密可调。
            BrowserViewMode::Gallery => return Task::none(),
        };
        self.change_view_density(target, next)
    }

    fn change_view_density(
        &mut self,
        target: ViewDensityTarget,
        next: impl FnOnce(ViewDensityLevel) -> ViewDensityLevel,
    ) -> Task<Message> {
        let density = match target {
            ViewDensityTarget::Columns => &mut self.user_config.columns_view_density,
            ViewDensityTarget::List => &mut self.user_config.list_view_density,
            ViewDensityTarget::Icons => &mut self.user_config.icons_view_density,
        };
        let changed = next(*density);
        if changed == *density {
            return Task::none();
        }
        *density = changed;
        // 换档改变可见范围，三种视图统一重新调度可见缩略图。
        self.clamp_visible_pane_viewports();
        Task::batch([
            self.persist_user_preferences_command(),
            self.schedule_thumbnail_refresh(),
        ])
    }
}

// 浏览内容区到密度档位的映射：侧栏、地址栏、预览和设置不参与密度缩放。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewDensityTarget {
    Columns,
    List,
    Icons,
}

fn view_density_target(region: &ScrollbarRegion) -> ViewDensityTarget {
    match region {
        ScrollbarRegion::PaneList(_) => ViewDensityTarget::List,
        ScrollbarRegion::PaneIcons(_) => ViewDensityTarget::Icons,
        ScrollbarRegion::ColumnBrowser(_) => ViewDensityTarget::Columns,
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
