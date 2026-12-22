use crate::task::Task;

use crate::model::{Message, SplitAxis, SPLIT_PORTION_TOTAL};

use super::FileBrowser;

impl FileBrowser {
    /// 拖着两个窗格中间的线，前一个窗格占 `share`（0–1）：跟着变，先不存。
    pub(super) fn drag_split_share(&mut self, share: f32) {
        let portion = (share * f32::from(SPLIT_PORTION_TOTAL)).round() as u16;
        self.pane_layout = self.pane_layout.with_first_portion(portion);
        self.clamp_visible_pane_viewports();
    }

    /// 拖完松开：记进会话。
    pub(super) fn choose_split_share(&mut self, share: f32) -> Task<Message> {
        self.drag_split_share(share);
        self.request_browser_session_save()
    }

    pub(crate) fn split_axis_extent(&self, axis: SplitAxis) -> f32 {
        match axis {
            SplitAxis::Horizontal => self.main_content_width().max(0.0),
            SplitAxis::Vertical => self.main_window_height.max(0.0),
        }
    }
}
