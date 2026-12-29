use file_operations::file_error_text;
use std::path::PathBuf;

use crate::task::Task;
use file_core::is_transfer_target_available;

use crate::app::archive_creation::{ArchiveCreationMessage, ArchiveCreationState};
use crate::model::Message;

pub(crate) fn check_archive_target_command(
    state: ArchiveCreationState,
    target: PathBuf,
) -> Task<Message> {
    let issued_state = state.clone();
    Task::perform(
        async move {
            is_transfer_target_available(target)
                .await
                .map_err(|error| file_error_text(&error))
        },
        move |available| {
            Message::ArchiveCreation(ArchiveCreationMessage::TargetChecked {
                state: issued_state.clone(),
                available,
            })
        },
    )
}
