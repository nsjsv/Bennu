
use crate::task::Task;
use crate::ui_request::UiRequest;

use crate::model::{
    FileDragHitTestBounds, FileDropLayoutRequest,
    Message,
};

pub(crate) enum FileDragHitTestBoundsRequest {
    Breadcrumbs(u64),
    FileDropLayout(FileDropLayoutRequest),
}

pub(crate) fn file_drag_hit_test_bounds_command(
    request: FileDragHitTestBoundsRequest,
) -> Task<Message> {
    crate::task::ask(UiRequest::MeasureDragTargets).map(move |measured| match &request {
        FileDragHitTestBoundsRequest::Breadcrumbs(generation) => {
            Message::BreadcrumbDropTargetBoundsMeasured(*generation, measured.bounds.breadcrumbs)
        }
        FileDragHitTestBoundsRequest::FileDropLayout(layout) => {
            Message::FileDropLayoutMeasured(*layout, measured.bounds)
        }
    })
}

/// 量到的落点（[`UiRequest::MeasureDragTargets`]）。
pub(crate) struct MeasuredDragTargets {
    pub(crate) bounds: FileDragHitTestBounds,
}

#[cfg(test)]
mod tests {
    

    

}
