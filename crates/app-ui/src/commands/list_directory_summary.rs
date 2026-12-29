use std::path::PathBuf;

use bennu_localization::io_error_text;

use crate::task::Task;
use tokio_util::sync::CancellationToken;

use crate::directory_summary::{count_directory_children, measure_directories, MeasureFailure};
use crate::model::{ListDirectorySummary, ListDirectorySummaryLoadRequest, Message};

pub(crate) fn load_list_directory_summary_command(
    request: ListDirectorySummaryLoadRequest,
) -> Task<Message> {
    let issued_request = request.clone();
    Task::perform(
        load_list_directory_summary(request.path, request.include_recursive_total_size),
        move |outcome| Message::ListDirectorySummaryLoaded(issued_request.clone(), outcome),
    )
}

async fn load_list_directory_summary(
    path: PathBuf,
    include_recursive_total_size: bool,
) -> Result<ListDirectorySummary, String> {
    let direct_path = path.clone();
    let direct_child_count =
        tokio::task::spawn_blocking(move || count_directory_children(&direct_path))
            .await
            .expect("数文件的线程不会崩")
            .map_err(|error| io_error_text(&error))?;
    let recursive_total_size = if include_recursive_total_size {
        let usage = measure_directories(&[path], &CancellationToken::new(), |_| {})
            .await
            .map_err(|failure| match failure {
                MeasureFailure::Cancelled => tr!("Canceled"),
                MeasureFailure::Unreadable(_, error) => io_error_text(&error),
            })?;
        Some(usage.into())
    } else {
        None
    };
    Ok(ListDirectorySummary {
        direct_child_count,
        recursive_total_size,
    })
}
