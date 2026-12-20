use std::path::Path;

use crate::task::{Task, UiTask};

use super::FileBrowser;
use crate::model::{BrowserPaneId, ColumnBrowserViewport, Message};
use crate::three_column_view::{column_directories, COLUMN_RESIZE_DIVIDER_WIDTH};
use crate::ui_request::{ScrollArea, UiRequest};

impl FileBrowser {

    pub(super) fn restore_visible_column_browser_viewports(&self) -> Task<Message> {
        let commands = self
            .pane_layout
            .visible_pane_ids()
            .into_iter()
            .map(|pane_id| self.restore_column_browser_viewport(pane_id))
            .collect::<Vec<_>>();
        Task::batch(commands)
    }

    fn restore_column_browser_viewport(&self, pane_id: BrowserPaneId) -> Task<Message> {
        let Some(viewport) = self.column_browser_viewport_for_pane(pane_id) else {
            return Task::none();
        };
        if viewport.offset_x <= f32::EPSILON || !viewport.offset_x.is_finite() {
            return Task::none();
        }
        Task::ui(UiRequest::ScrollTo {
            area: ScrollArea::Columns(pane_id),
            x: Some(viewport.offset_x),
            y: Some(0.0),
        })
    }

    fn column_browser_viewport_for_pane(
        &self,
        pane_id: BrowserPaneId,
    ) -> Option<ColumnBrowserViewport> {
        self.pane_by_id(pane_id)
            .map(|pane| pane.column_browser_viewport)
    }

    pub(super) fn focus_latest_column(&self) -> Task<Message> {
        self.reveal_column_index(column_directories(self).len().saturating_sub(1))
    }

    pub(super) fn focus_column_containing_path(&self, path: &Path) -> Task<Message> {
        let Some(column_index) = self.column_index_containing_path(path) else {
            return Task::none();
        };
        self.reveal_column_index(column_index)
    }

    fn column_index_containing_path(&self, path: &Path) -> Option<usize> {
        let directory = path.parent().or(self.tab().current_directory())?;
        column_directories(self)
            .iter()
            .position(|column_directory| column_directory == directory)
    }

    fn reveal_column_index(&self, column_index: usize) -> Task<Message> {
        let pane_id = self.active_pane_id();
        let column_left_x = (0..column_index)
            .map(|index| self.column_width(pane_id, index) + COLUMN_RESIZE_DIVIDER_WIDTH)
            .sum::<f32>();
        Task::ui(UiRequest::RevealColumns {
            pane: pane_id,
            left: column_left_x,
            right: column_left_x + self.column_width(pane_id, column_index),
        })
    }
}

#[cfg(test)]
mod tests {
    

}
