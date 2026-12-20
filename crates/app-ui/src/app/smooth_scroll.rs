#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use bennu_ui_types::mouse;
use crate::task::Task;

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
        let Some(target) = view_density_target(&region) else {
            return Task::none();
        };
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
        Task::batch([
            self.persist_user_preferences_command(),
            self.clamp_visible_pane_viewports(),
            self.schedule_thumbnail_refresh(),
        ])
    }
}

pub(crate) fn smooth_scroll_id(region: &ScrollbarRegion) -> bennu_ui_types::widget::Id {
    match region {
        ScrollbarRegion::AddressBar(pane_id) => {
            bennu_ui_types::widget::Id::from(format!("address-bar-{}", pane_id.key()))
        }
        ScrollbarRegion::TabStrip(pane_id) => {
            bennu_ui_types::widget::Id::from(format!("tab-strip-{}", pane_id.key()))
        }
        ScrollbarRegion::PaneList(pane_id) => {
            bennu_ui_types::widget::Id::from(format!("pane-list-{}", pane_id.key()))
        }
        ScrollbarRegion::PaneIcons(pane_id) => {
            bennu_ui_types::widget::Id::from(format!("pane-icons-{}", pane_id.key()))
        }
        ScrollbarRegion::ColumnBrowser(pane_id) => {
            bennu_ui_types::widget::Id::from(format!("column-browser-{}", pane_id.key()))
        }
        ScrollbarRegion::Column { pane_id, directory } => bennu_ui_types::widget::Id::from(format!(
            "column-scroll-{}-{}",
            pane_id.key(),
            path_hash(directory)
        )),
        ScrollbarRegion::PreviewDocument => bennu_ui_types::widget::Id::new("preview-document"),
    }
}

// 浏览内容区到密度档位的映射：侧栏、地址栏、预览和设置不参与密度缩放。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewDensityTarget {
    Columns,
    List,
    Icons,
}

fn view_density_target(region: &ScrollbarRegion) -> Option<ViewDensityTarget> {
    match region {
        ScrollbarRegion::PaneList(_) => Some(ViewDensityTarget::List),
        ScrollbarRegion::PaneIcons(_) => Some(ViewDensityTarget::Icons),
        ScrollbarRegion::Column { .. } | ScrollbarRegion::ColumnBrowser(_) => {
            Some(ViewDensityTarget::Columns)
        }
        _ => None,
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

pub(crate) fn path_hash(path: &Path) -> String {
    let mut hasher = blake3::Hasher::new();
    #[cfg(unix)]
    {
        hasher.update(path.as_os_str().as_bytes());
    }
    #[cfg(not(unix))]
    {
        hasher.update(path.to_string_lossy().as_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

#[cfg(test)]
mod icon_grid_tests;

#[cfg(test)]
mod tests {
    

    
    
    

}
