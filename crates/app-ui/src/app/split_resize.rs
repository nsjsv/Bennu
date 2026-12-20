use crate::task::Task;
use bennu_ui_types::Point;

use crate::model::{Message, SplitAxis};

use super::FileBrowser;

#[derive(Debug, Clone, Copy)]
pub(super) struct SplitResizeDrag {
    axis: SplitAxis,
    pointer_at_press: f32,
    portion_at_press: u16,
    axis_extent: f32,
    changed: bool,
}

impl FileBrowser {

    pub(super) fn update_split_resize(&mut self, position: Point) {
        let Some(drag) = self.split_resize_drag else {
            return;
        };
        let usable_extent = (drag.axis_extent - crate::model::SPLIT_DIVIDER_WIDTH).max(1.0);
        let delta = drag.axis.pointer_coordinate(position) - drag.pointer_at_press;
        let requested = drag.portion_at_press as f32
            + delta / usable_extent * crate::model::SPLIT_PORTION_TOTAL as f32;
        let next = self
            .pane_layout
            .effective_split_portions(drag.axis_extent)
            .0;
        let requested = requested
            .round()
            .clamp(1.0, (crate::model::SPLIT_PORTION_TOTAL - 1) as f32)
            as u16;
        let effective = self
            .pane_layout
            .with_first_portion(requested)
            .effective_split_portions(drag.axis_extent)
            .0;
        if effective != next {
            self.pane_layout = self.pane_layout.with_first_portion(effective);
            if let Some(active_drag) = &mut self.split_resize_drag {
                active_drag.changed = true;
            }
        }
    }

    pub(super) fn finish_split_resize(&mut self) -> Task<Message> {
        let Some(drag) = self.split_resize_drag.take() else {
            return Task::none();
        };
        if drag.changed {
            self.request_browser_session_save()
        } else {
            Task::none()
        }
    }

    pub(crate) fn split_axis_extent(&self, axis: SplitAxis) -> f32 {
        match axis {
            SplitAxis::Horizontal => self.main_content_width().max(0.0),
            SplitAxis::Vertical => self.main_window_height.max(0.0),
        }
    }
}

impl SplitAxis {
    fn pointer_coordinate(self, position: Point) -> f32 {
        match self {
            Self::Horizontal => position.x,
            Self::Vertical => position.y,
        }
    }
}

#[cfg(test)]
mod tests {
    
    
    

}
