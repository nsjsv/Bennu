
use crate::task::Task;

use crate::file_drag_hit_test_bounds::{
    file_drag_hit_test_bounds_command, FileDragHitTestBoundsRequest, };
use crate::model::Message;

pub(crate) fn breadcrumb_drop_target_bounds_command(generation: u64) -> Task<Message> {
    file_drag_hit_test_bounds_command(FileDragHitTestBoundsRequest::Breadcrumbs(generation))
}
