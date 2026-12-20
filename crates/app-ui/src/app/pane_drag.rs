use crate::task::Task;
use iced::{event, Point};

use super::{FileBrowser, POINTER_DRAG_ACTIVATION_DISTANCE};
use crate::model::{
    BrowserPaneId, BrowserPaneLayout, FileDragNativeDndState, FileDragPhase,
    Message, PaneDragState, PaneDropTarget,
    SplitRegion,
};

const PANE_DROP_CENTER_FRACTION: f32 = 0.28;

#[derive(Debug, Clone, Copy)]
struct PaneDragContentBounds {
    top_left: Point,
    width: f32,
    height: f32,
}

#[derive(Debug, Clone, Copy)]
struct PaneDragPromotion {
    source_pane_id: BrowserPaneId,
    phase: FileDragPhase,
}

impl FileBrowser {
    pub(super) fn ctrl_shift_pane_drag_shortcut_is_pressed(&self) -> bool {
        self.keyboard_modifiers.control()
            && self.keyboard_modifiers.shift()
            && matches!(self.pane_layout, BrowserPaneLayout::Split { .. })
    }

    pub(super) fn start_ctrl_shift_pane_drag(&mut self, status: event::Status) -> bool {
        if !self.ctrl_shift_pane_drag_shortcut_is_pressed() {
            return false;
        }
        if !self.pane_drag_can_start(status) {
            return false;
        }

        let Some(source_pane_id) = self.hovered_pane_id else {
            return false;
        };
        if self.pane_by_id(source_pane_id).is_none() {
            return false;
        }

        self.pane_drag_pointer_press = None;
        self.pane_drag = Some(PaneDragState {
            source_pane_id,
            phase: FileDragPhase::WaitingForMovement {
                origin: self.cursor_or_origin(),
            },
            target: None,
        });
        true
    }

    pub(super) fn promote_ctrl_shift_pane_drag_from_active_pointer_drag(&mut self) -> bool {
        if !self.ctrl_shift_pane_drag_shortcut_is_pressed()
            || !self.pane_drag_can_take_over_active_pointer_drag()
        {
            return false;
        }

        let Some(promotion) = self.active_pointer_drag_for_pane_drag() else {
            return false;
        };
        let source_pane_id = promotion.source_pane_id;
        if self.pane_by_id(source_pane_id).is_none() {
            return false;
        }

        self.pane_drag_pointer_press = None;
        self.cancel_file_drag_interaction();
        self.drag_selection_anchor = None;
        self.sidebar_bookmark_drop_slot = None;
        self.pane_drag = Some(PaneDragState {
            source_pane_id,
            phase: promotion.phase,
            target: None,
        });
        true
    }

    pub(super) fn update_pane_drag(&mut self, position: Point) {
        let mut source_pane_id = None;
        if let Some(drag) = &mut self.pane_drag {
            if let FileDragPhase::WaitingForMovement { origin } = drag.phase {
                let delta_x = position.x - origin.x;
                let delta_y = position.y - origin.y;
                if delta_x * delta_x + delta_y * delta_y
                    >= POINTER_DRAG_ACTIVATION_DISTANCE * POINTER_DRAG_ACTIVATION_DISTANCE
                {
                    drag.phase = FileDragPhase::Dragging;
                }
            }

            if drag.is_dragging() {
                source_pane_id = Some(drag.source_pane_id);
            }
        }

        let Some(source_pane_id) = source_pane_id else {
            return;
        };
        let target = self.pane_drop_target_at(source_pane_id, position);
        if let Some(drag) = &mut self.pane_drag {
            drag.target = target;
        }
    }

    pub(super) fn finish_pane_drag(&mut self) -> Task<Message> {
        self.pane_drag_pointer_press = None;
        let Some(drag) = self.pane_drag.take() else {
            return Task::none();
        };
        if !drag.is_dragging() {
            return Task::none();
        }

        match drag.target {
            Some(PaneDropTarget::Merge(target_pane_id)) => {
                // 拖过去的那一侧是用户正在看的，合并后切到它原来的当前标签页。
                if let Some(dragged_tab_id) =
                    self.merge_pane_into(drag.source_pane_id, target_pane_id)
                {
                    if let Some(target) = self.pane_by_id_mut(target_pane_id) {
                        target.activate_tab(dragged_tab_id);
                    }
                    self.reset_active_pane_context();
                }
                // 合并把布局改回 Single 并增删 panes；与会话保存不变量对齐。
                self.request_browser_session_save()
            }
            Some(PaneDropTarget::Split(region)) => {
                self.move_dragged_pane_to_split_region(drag.source_pane_id, region);
                self.request_browser_session_save()
            }
            None => Task::none(),
        }
    }

    fn pane_drag_can_start(&self, status: event::Status) -> bool {
        let pointer_status_allows_start = match status {
            event::Status::Ignored => true,
            event::Status::Captured => {
                self.cursor_over_browser_content_pane.is_some() && self.renaming.is_none()
            }
        };
        pointer_status_allows_start
            && self.pane_drag.is_none()
            && self.pane_drag_shared_state_allows_start()
            && self.file_drag.is_none()
    }

    fn pane_drag_can_take_over_active_pointer_drag(&self) -> bool {
        self.pane_drag.is_none()
            && self.pane_drag_shared_state_allows_start()
            && self.active_pointer_drag_for_pane_drag().is_some()
    }

    fn pane_drag_shared_state_allows_start(&self) -> bool {
        self.destructive_action_confirmation.is_none()
            && self.transfer_conflict.is_none()
            && self.context_menu.is_none()
            && self.open_with.is_none()
            && self.address_editing.is_none()
            && !self.operation_queue_interaction_is_open()
            && self.tab_drag.is_none()
            && self.sidebar_bookmark_drag.is_none()
            && self.sidebar_resize_drag.is_none()
            && self.column_resize_drag.is_none()
    }

    fn active_pointer_drag_for_pane_drag(&self) -> Option<PaneDragPromotion> {
        if let Some(file_drag) = &self.file_drag {
            return (file_drag.native_dnd == FileDragNativeDndState::NotRequested).then_some(
                PaneDragPromotion {
                    source_pane_id: self.active_pane_id(),
                    phase: file_drag.phase,
                },
            );
        }

        self.pane_drag_pointer_press.map(|press| PaneDragPromotion {
            source_pane_id: press.source_pane_id,
            phase: FileDragPhase::WaitingForMovement {
                origin: press.origin,
            },
        })
    }

    fn operation_queue_interaction_is_open(&self) -> bool {
        self.operation_queue.is_panel_open()
    }

    fn pane_drop_target_at(
        &self,
        source_pane_id: BrowserPaneId,
        position: Point,
    ) -> Option<PaneDropTarget> {
        let BrowserPaneLayout::Split { first, second, .. } = self.pane_layout else {
            return None;
        };
        let merge_target_pane_id = other_split_pane_id(source_pane_id, first, second)?;
        let bounds = self.pane_drag_content_bounds();
        bounds
            .contains(position)
            .then(|| bounds.drop_target_at(position, merge_target_pane_id))
    }

    fn move_dragged_pane_to_split_region(
        &mut self,
        source_pane_id: BrowserPaneId,
        region: SplitRegion,
    ) {
        let BrowserPaneLayout::Split {
            axis,
            first,
            second,
            first_portion,
            ..
        } = self.pane_layout
        else {
            return;
        };
        let Some(other_pane_id) = other_split_pane_id(source_pane_id, first, second) else {
            return;
        };

        let (first, second) = if region.places_dragged_first() {
            (source_pane_id, other_pane_id)
        } else {
            (other_pane_id, source_pane_id)
        };
        self.pane_layout = BrowserPaneLayout::Split {
            axis: region.axis(),
            first,
            second,
            active: source_pane_id,
            first_portion: if axis == region.axis() {
                first_portion
            } else {
                500
            },
        };

        self.reset_active_pane_context();
    }

    /// 把 `source` 窗格的标签页接到 `target` 后面，布局回到单窗格；`target` 的当前标签页不变，
    /// 要切到哪个由调用方决定。返回 `source` 原来的当前标签页。
    pub(super) fn merge_pane_into(
        &mut self,
        source_pane_id: BrowserPaneId,
        target_pane_id: BrowserPaneId,
    ) -> Option<usize> {
        if source_pane_id == target_pane_id || self.pane_by_id(target_pane_id).is_none() {
            return None;
        }
        let source_index = self
            .panes
            .iter()
            .position(|pane| pane.id == source_pane_id)?;

        let source = self.panes.remove(source_index);
        self.icon_grid_viewports.remove(&source_pane_id);
        let target = self
            .pane_by_id_mut(target_pane_id)
            .expect("the target pane was checked above");
        target.tabs.extend(source.tabs);

        self.pane_layout = BrowserPaneLayout::Single {
            active: target_pane_id,
        };
        Some(source.active_tab_id)
    }

    fn pane_drag_content_bounds(&self) -> PaneDragContentBounds {
        let sidebar_width = self.sidebar_layout_width();
        PaneDragContentBounds {
            top_left: Point::new(sidebar_width, 0.0),
            width: (self.main_window_width - sidebar_width).max(1.0),
            height: self.main_window_height.max(1.0),
        }
    }

}

impl PaneDragContentBounds {
    fn contains(self, position: Point) -> bool {
        position.x >= self.top_left.x
            && position.x <= self.top_left.x + self.width
            && position.y >= self.top_left.y
            && position.y <= self.top_left.y + self.height
    }

    fn drop_target_at(
        self,
        position: Point,
        merge_target_pane_id: BrowserPaneId,
    ) -> PaneDropTarget {
        let local_x = ((position.x - self.top_left.x) / self.width).clamp(0.0, 1.0);
        let local_y = ((position.y - self.top_left.y) / self.height).clamp(0.0, 1.0);
        let center_min = PANE_DROP_CENTER_FRACTION;
        let center_max = 1.0 - PANE_DROP_CENTER_FRACTION;
        if local_x >= center_min
            && local_x <= center_max
            && local_y >= center_min
            && local_y <= center_max
        {
            return PaneDropTarget::Merge(merge_target_pane_id);
        }

        PaneDropTarget::Split(closest_split_region(local_x, local_y))
    }

}

fn closest_split_region(local_x: f32, local_y: f32) -> SplitRegion {
    let mut closest_distance = local_x;
    let mut region = SplitRegion::Left;
    let right_distance = 1.0 - local_x;
    if right_distance < closest_distance {
        closest_distance = right_distance;
        region = SplitRegion::Right;
    }
    if local_y < closest_distance {
        closest_distance = local_y;
        region = SplitRegion::Top;
    }
    if 1.0 - local_y < closest_distance {
        region = SplitRegion::Bottom;
    }
    region
}

fn other_split_pane_id(
    source_pane_id: BrowserPaneId,
    first: BrowserPaneId,
    second: BrowserPaneId,
) -> Option<BrowserPaneId> {
    if source_pane_id == first {
        Some(second)
    } else if source_pane_id == second {
        Some(first)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    
    
    use std::path::PathBuf;

    use iced::Point;

    use super::*;
    use crate::config;
    use crate::model::{
        BrowserPane, BrowserTab, DirectoryCollectionPhase,
        SplitAxis,
    };

    fn split_browser_for_test() -> FileBrowser {
        split_browser_for_test_with(config::default_user_config())
    }

    fn loaded_tab(id: usize, directory: PathBuf) -> BrowserTab {
        let mut tab = BrowserTab::directory(id, directory);
        tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
        tab
    }

    fn split_browser_for_test_with(config: config::UserConfig) -> FileBrowser {
        let left_tab = loaded_tab(0, PathBuf::from("/workspace/left"));
        let right_tab = loaded_tab(1, PathBuf::from("/workspace/right"));
        let (mut browser, _) = FileBrowser::new(config);

        browser.sidebar_width_when_shown = 0.0;
        browser.main_window_width = 200.0;
        browser.main_window_height = 100.0;
        browser.pane_layout = BrowserPaneLayout::Split {
            axis: SplitAxis::Horizontal,
            first: BrowserPaneId::PRIMARY,
            second: BrowserPaneId(1),
            active: BrowserPaneId::PRIMARY,
            first_portion: 500,
        };
        browser.panes = vec![
            BrowserPane::new(BrowserPaneId::PRIMARY, left_tab),
            BrowserPane::new(BrowserPaneId(1), right_tab),
        ];
        browser
    }

    #[test]
    fn pane_drag_content_center_targets_merge() {
        let mut browser = split_browser_for_test();
        browser.pane_drag = Some(PaneDragState {
            source_pane_id: BrowserPaneId::PRIMARY,
            phase: FileDragPhase::Dragging,
            target: None,
        });

        browser.update_pane_drag(Point::new(100.0, 50.0));

        assert_eq!(
            browser.pane_drag.as_ref().and_then(|drag| drag.target),
            Some(PaneDropTarget::Merge(BrowserPaneId(1)))
        );
    }

    fn split_browser_with_save_enabled() -> FileBrowser {
        let mut config = config::ui_thread_startup_config();
        config.startup_location_policy = config::StartupLocationPolicy::PreviousSession;
        config.save_view_state = config.startup_location_policy.saves_view_state();
        split_browser_for_test_with(config)
    }

    #[test]
    fn pane_drag_merge_finish_requests_session_save() {
        let mut browser = split_browser_with_save_enabled();
        browser.pane_drag = Some(PaneDragState {
            source_pane_id: BrowserPaneId::PRIMARY,
            phase: FileDragPhase::Dragging,
            target: Some(PaneDropTarget::Merge(BrowserPaneId(1))),
        });

        drop(browser.finish_pane_drag());

        assert!(matches!(
            browser.pane_layout,
            BrowserPaneLayout::Single { .. }
        ));
        assert!(browser.pending_browser_session_save);
    }

    #[test]
    fn pane_drag_split_region_finish_requests_session_save() {
        let mut browser = split_browser_with_save_enabled();
        browser.pane_drag = Some(PaneDragState {
            source_pane_id: BrowserPaneId::PRIMARY,
            phase: FileDragPhase::Dragging,
            target: Some(PaneDropTarget::Split(SplitRegion::Right)),
        });

        drop(browser.finish_pane_drag());

        let BrowserPaneLayout::Split { first, second, .. } = browser.pane_layout else {
            panic!("expected split pane layout");
        };
        // 拖到 Right 区域：源窗格排第二位，另一栏排第一。
        assert_eq!(second, BrowserPaneId::PRIMARY);
        assert_eq!(first, BrowserPaneId(1));
        assert!(browser.pending_browser_session_save);
    }

    #[test]
    fn pane_drag_without_drop_target_does_not_request_session_save() {
        let mut browser = split_browser_with_save_enabled();
        browser.pane_drag = Some(PaneDragState {
            source_pane_id: BrowserPaneId::PRIMARY,
            phase: FileDragPhase::Dragging,
            target: None,
        });

        drop(browser.finish_pane_drag());

        assert!(!browser.pending_browser_session_save);
    }
}
