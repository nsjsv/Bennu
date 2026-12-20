use super::FileBrowser;
use crate::task::{Task, UiTask};
use iced::{mouse, window, Point};

use crate::model::Message;

impl FileBrowser {
    pub(super) fn clear_pointer_driven_interaction_state(&mut self) {
        self.tab_drag = None;
        self.pane_drag = None;
        self.pane_drag_pointer_press = None;
        self.cancel_file_drag_interaction();
        self.drag_selection_anchor = None;
        self.sidebar_bookmark_drag = None;
        self.sidebar_bookmark_drop_slot = None;
        self.sidebar_resize_drag = None;
        self.column_resize_drag = None;
        self.list_column_resize_drag = None;
        self.list_column_reorder_drag = None;
        self.split_resize_drag = None;
        self.hovered_list_header_column = None;
    }

    pub(super) fn finish_pointer_drag_interactions(&mut self) -> Task<Message> {
        let tab_drag_finished = self.finish_tab_drag();
        let pane_drag_finished = self.finish_pane_drag();
        self.finish_batch_rename_preview_drag();
        self.finish_terminal_panel_pointer_interaction();
        // 任何窗口里的左键释放都结束图片平移（两个面）；面板内释放由
        // mouse_area 的 PanEnded 先行处理，这里只是兜底。
        let viewports = &mut self.preview_engine.image_viewports;
        viewports.window.panning = false;
        viewports.panel.panning = false;
        Task::batch([
            tab_drag_finished,
            pane_drag_finished,
            self.finish_sidebar_bookmark_drag(),
            self.finish_sidebar_resize_drag_command(),
            self.finish_column_resize_drag_command(),
            self.finish_sqlite_tables_resize_drag(),
            self.finish_list_column_resize_drag_command(),
            self.finish_list_column_reorder_drag_command(),
            self.finish_split_resize(),
            self.finish_drag_selection(None),
            self.schedule_thumbnail_refresh(),
            self.request_breadcrumb_drop_target_bounds_measurement(),
        ])
    }

    pub(super) fn hold_pointer(&mut self, window: window::Id, button: mouse::Button) {
        if button == mouse::Button::Left {
            self.pointer_held_window = Some(window);
        }
    }

    pub(super) fn release_pointer(&mut self) {
        self.pointer_held_window = None;
    }

    pub(super) fn update_pointer_motion(
        &mut self,
        window: window::Id,
        position: Point,
    ) -> Task<Message> {
        if self.preview_engine.preview_window == Some(window) {
            self.cursor_position.set(Some(position));
            let preview_engine = &mut self.preview_engine;
            preview_engine.update_sqlite_tables_resize_drag(position);
            return crate::task::Task::preview(
                preview_engine
                    .preview_pointer_moved(position.y)
                    .map(Message::Preview),
            );
        }
        if window == self.main_window && self.main_window_video_fullscreen {
            return crate::task::Task::preview(
                self.preview_engine
                    .preview_pointer_moved(position.y)
                    .map(Message::Preview),
            );
        }
        if window != self.main_window {
            return Task::none();
        }
        self.cursor_position.set(Some(position));
        self.promote_ctrl_shift_pane_drag_from_active_pointer_drag();
        self.update_tab_drag(position);
        self.update_pane_drag(position);
        let file_drag_command = self.update_file_drag(position);
        self.update_file_drag_edge_scroll(position);
        self.update_sidebar_bookmark_drag(position);
        self.update_sidebar_resize_drag(position);
        self.update_column_resize_drag(position);
        self.update_list_column_resize_drag(position);
        self.update_split_resize(position);
        self.update_list_column_reorder_drag(position);
        self.update_terminal_panel_resize_drag(position);
        self.update_terminal_tab_drag(position);
        self.update_toolbar_drag(position);
        // 面板边界拖拽逐帧改变窗格的宽高，视口跟着收。
        let pane_resize_command = if self.pane_boundary_drag_is_active() {
            self.clamp_visible_pane_viewports()
        } else {
            Task::none()
        };
        Task::batch([file_drag_command, pane_resize_command])
    }

    fn pane_boundary_drag_is_active(&self) -> bool {
        self.sidebar_resize_drag.is_some()
            || self.split_resize_drag.is_some()
            || self.terminal_panel.is_resizing()
    }
}

#[cfg(test)]
mod tests {
    

    
    

}
