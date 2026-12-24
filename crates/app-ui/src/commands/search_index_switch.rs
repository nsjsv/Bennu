//! 关索引：停掉本身份的服务 unit，确认它没有进程了，再删索引库。删库只在用户在对话框里确认关掉索引时做。

use std::path::PathBuf;

use file_search::{remove_search_index, search_index_database_in, SearchRuntimeIdentity};
use crate::task::Task;

use super::search_service_systemd::{SearchUnitAction, SearchUnitController};
use crate::model::Message;

pub(crate) fn turn_off_search_index_command() -> Task<Message> {
    Task::perform(turn_off_search_index(), Message::SearchIndexTurnedOff)
}

async fn turn_off_search_index() -> Result<(), String> {
    let runtime_identity =
        SearchRuntimeIdentity::from_environment().map_err(|error| error.to_string())?;
    turn_off_search_index_with(
        &SearchUnitController::system(runtime_identity),
        search_index_database_in(&file_core::app_dirs::app_data_dir()),
    )
    .await
}

/// 删不删看停完之后 unit 还有没有进程，不看 stop 本身成没成功：服务本来就没在跑时 stop 也可能报错，
/// 而进程还在时删库，服务会接着往已经没有名字的文件里写。
async fn turn_off_search_index_with(
    unit_controller: &SearchUnitController,
    database_path: PathBuf,
) -> Result<(), String> {
    let stopped = unit_controller.execute(SearchUnitAction::Stop).await;
    let snapshot = unit_controller.show().await?;
    if snapshot.may_have_processes() {
        return Err(match stopped {
            Err(error) => format!("{error}; the search index was kept"),
            Ok(_) => format!(
                "the search service is still running after stop, so the search index was kept: {}",
                snapshot.description()
            ),
        });
    }
    tokio::task::spawn_blocking(move || remove_search_index(&database_path))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("could not remove the search index: {error}"))
}

#[cfg(test)]
#[path = "search_index_switch_tests.rs"]
mod tests;
