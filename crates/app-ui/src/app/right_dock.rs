//! 右侧停靠区在主窗口里：开关、拖宽、格间分隔线、拖面板换位置、右键菜单、写盘，以及格子的
//! 几何（预览视口、拖放落点、分隔线都按它算）。布局本身的规则在 [`crate::right_dock`]。

use bennu_ui_types::{Point, Rectangle, Size};
use crate::task::Task;

use super::FileBrowser;
use crate::model::Message;
use crate::right_dock::{DockPanel, DropTarget, PORTION_SCALE};

/// 左缘拖宽带的宽度。
pub(crate) const RESIZE_HANDLE_WIDTH: f32 = 6.0;
/// 格间分隔线（整条是拖动热区）的高度，跟窗格分隔线一样。
pub(crate) const DIVIDER_HEIGHT: f32 = crate::model::SPLIT_DIVIDER_WIDTH;
/// 标题栏、标签条的高度。
pub(crate) const HEADER_HEIGHT: f32 = 28.0;
/// 每格内容区（标题栏、标签条下面）至少这么高：份额分高度和拖分隔线都不会把一格压得更矮。
const MIN_GROUP_CONTENT_HEIGHT: f32 = 80.0;
/// 停靠区最宽：窗格区至少留一栏宽。
const MIN_BROWSER_AREA_WIDTH: f32 = crate::config::MIN_COLUMN_WIDTH;

#[derive(Debug, Clone)]
pub(crate) enum RightDockMessage {
    /// 工具栏按钮、Alt+P：显示或隐藏整个右侧栏。
    VisibilityToggled,
    PanelClosed(DockPanel),
    /// 右键菜单里点了某个面板：开着就关，关着就开。
    PanelToggled(DockPanel),
    LockToggled,
    /// Tondo 画的栏自己认手势，交来的是结果：左缘拖着改宽（只改内存）、松开时的宽（存下来）。
    WidthDragged(f32),
    WidthChosen(f32),
    /// 第几格下面的缝拖着：上面那格在两格剩下的高里占几成；松开时的那次存下来。
    SplitDragged(usize, f32),
    SplitChosen(usize, f32),
    /// 点了一个面板的标签。
    PanelChosen(DockPanel),
    /// 一个面板拖到了别处。
    PanelMoved(DockPanel, DropTarget),
    /// 预览那一格排出来多大（Tondo 量的，准的）：看图缩放、拖动按它算。
    PreviewMeasured(bennu_preview::preview::PreviewSize),
}

/// 一格在窗口里的位置，和它标题栏（或标签条）的高度。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GroupFrame {
    pub(crate) bounds: Rectangle,
    pub(crate) header_height: f32,
}

impl FileBrowser {
    pub(super) fn handle_right_dock_message(&mut self, message: RightDockMessage) -> Task<Message> {
        match message {
            RightDockMessage::VisibilityToggled => {
                self.right_dock.toggle_visible();
                return self.right_dock_changed();
            }
            RightDockMessage::PanelClosed(panel) => {
                self.right_dock.close(panel);
                return self.right_dock_changed();
            }
            // 菜单里的勾是「在栏里」：在就关，不在就开（藏在别的标签后面的也算在）。
            RightDockMessage::PanelToggled(panel) => {
                self.context_menu = None;
                if self.right_dock.layout().contains(panel) {
                    self.right_dock.close(panel);
                } else {
                    self.right_dock.open(panel);
                }
                return self.right_dock_changed();
            }
            RightDockMessage::LockToggled => {
                self.context_menu = None;
                self.right_dock.toggle_locked();
                return self.right_dock_changed();
            }
            RightDockMessage::WidthDragged(width) => self.right_dock.set_width(width),
            RightDockMessage::WidthChosen(width) => {
                self.right_dock.set_width(width);
                return self.right_dock_changed();
            }
            RightDockMessage::SplitDragged(upper, share) => self.right_dock.set_split(upper, share),
            RightDockMessage::SplitChosen(upper, share) => {
                self.right_dock.set_split(upper, share);
                return self.right_dock_changed();
            }
            RightDockMessage::PanelChosen(panel) => {
                self.right_dock.select(panel);
                return self.right_dock_changed();
            }
            RightDockMessage::PanelMoved(panel, target) => {
                self.right_dock.move_panel(panel, target);
                return self.right_dock_changed();
            }
            // 量到了就记下；出口（`update` 的收尾）再让预览按新大小看要不要补像素。
            RightDockMessage::PreviewMeasured(size) => {
                self.measure_right_preview_panel(size);
                return Task::none();
            }
        }
        // 拖动开始时别的指针手势让路，跟侧栏拖宽一样。
        self.drag_selection_anchor = None;
        Task::none()
    }

    /// 快捷键、右键菜单：开或关一个面板（栏隐藏时打开它会把栏一起显示）。
    pub(crate) fn toggle_dock_panel(&mut self, panel: DockPanel) -> Task<Message> {
        self.right_dock.toggle_panel(panel);
        self.right_dock_changed()
    }

    pub(crate) fn toggle_right_dock_lock(&mut self) -> Task<Message> {
        self.right_dock.toggle_locked();
        self.right_dock_changed()
    }

    pub(crate) fn toggle_right_dock(&mut self) -> Task<Message> {
        self.handle_right_dock_message(RightDockMessage::VisibilityToggled)
    }

    /// 布局改完：写盘；栏的宽度、显示与否会改窗格区宽度，视口跟着收。
    fn right_dock_changed(&mut self) -> Task<Message> {
        // 任务面板显示出来就收起右下角弹出的任务列表：两处一样的东西不同时开着。
        if self.right_dock.layout().shows(DockPanel::TaskLog) {
            self.operation_queue.close_panel();
        }
        self.user_config.right_dock = self.right_dock.layout().clone();
        Task::batch([
            self.persist_user_preferences_command(),
            self.clamp_visible_pane_viewports(),
        ])
    }

    /// 运行时生效的宽度：存的宽度再按当前窗口收；栏和窗格同排，窗格区至少留一栏宽。
    pub(crate) fn right_dock_effective_width(&self) -> f32 {
        self.right_dock_width_for_window(self.right_dock.layout().width())
    }

    fn right_dock_width_for_window(&self, width: f32) -> f32 {
        let max_width = (self.main_content_width() - MIN_BROWSER_AREA_WIDTH).max(1.0);
        crate::config::normalize_right_dock_width(width).min(max_width)
    }

    /// 栏显示时占掉的宽度，没显示是 0。
    pub(crate) fn right_dock_layout_width(&self) -> f32 {
        if self.right_dock.layout().is_visible() {
            self.right_dock_effective_width()
        } else {
            0.0
        }
    }

    /// 每格在窗口里的位置，从上到下：渲染、预览视口、拖放落点、分隔线拖动共用的唯一一份。
    /// 栏从窗格区顶上开始，到终端抽屉上沿为止，贴着窗口右边；高度见 [`group_heights`]。
    pub(crate) fn right_dock_group_frames(&self) -> Vec<GroupFrame> {
        let layout = self.right_dock.layout();
        let groups = layout.groups();
        let top = self.main_panes_area_top();
        let bottom = self.main_window_height - crate::view::bottom_drawer_height(self);
        let dividers = DIVIDER_HEIGHT * groups.len().saturating_sub(1) as f32;
        let available = (bottom - top - dividers).max(0.0);
        let portions_and_headers: Vec<(u16, f32)> = groups
            .iter()
            .map(|group| {
                (
                    group.portion(),
                    header_height(layout.is_locked(), group.panels().len()),
                )
            })
            .collect();
        let heights = group_heights(available, &portions_and_headers);
        let width = self.right_dock_effective_width();
        let left = self.main_window_width - width;
        let mut y = top;
        portions_and_headers
            .iter()
            .zip(heights)
            .map(|(&(_, header), height)| {
                let frame = GroupFrame {
                    bounds: Rectangle::new(Point::new(left, y), Size::new(width, height)),
                    header_height: header,
                };
                y += height + DIVIDER_HEIGHT;
                frame
            })
            .collect()
    }

    /// 某个面板那格的内容区（标题栏下面）；面板不在栏里时是 None。
    pub(crate) fn right_dock_panel_area(&self, panel: DockPanel) -> Option<Rectangle> {
        let index = self
            .right_dock
            .layout()
            .groups()
            .iter()
            .position(|group| group.panels().contains(&panel))?;
        let frame = self.right_dock_group_frames().get(index).copied()?;
        let mut area = frame.bounds;
        area.y += frame.header_height;
        area.height = (area.height - frame.header_height).max(0.0);
        Some(area)
    }

}

/// 一格至少这么高：标题栏（或标签条）加上内容区的最小高度。
fn min_group_height(header_height: f32) -> f32 {
    header_height + MIN_GROUP_CONTENT_HEIGHT
}

/// 各格的像素高度（`available` 已去掉分隔线），元素是（份额，标题栏高度）。每格先拿最小高度，
/// 剩下的按份额分；剩的不够（栏太矮）时不看份额，各格平分，不让哪一格被挤没。份额合计是
/// [`PORTION_SCALE`]，所以高度合计正好是 `available`。
fn group_heights(available: f32, portions_and_headers: &[(u16, f32)]) -> Vec<f32> {
    let minimums: Vec<f32> = portions_and_headers
        .iter()
        .map(|&(_, header)| min_group_height(header))
        .collect();
    let spare = available - minimums.iter().sum::<f32>();
    if spare <= 0.0 {
        return vec![available / portions_and_headers.len() as f32; portions_and_headers.len()];
    }
    portions_and_headers
        .iter()
        .zip(minimums)
        .map(|(&(portion, _), minimum)| {
            minimum + spare * f32::from(portion) / f32::from(PORTION_SCALE)
        })
        .collect()
}

/// 锁定时只有一个面板的格子没有标题栏；叠了几个时总有标签条；解锁时总有标题栏。
pub(crate) fn header_height(locked: bool, panel_count: usize) -> f32 {
    if locked && panel_count == 1 {
        0.0
    } else {
        HEADER_HEIGHT
    }
}

#[cfg(test)]
#[path = "right_dock_tests.rs"]
mod tests;
