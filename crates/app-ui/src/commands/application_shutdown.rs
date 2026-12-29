use crate::task::Task;
use bennu_state::{StateDatabase, StoredApplicationShutdown};

use crate::model::Message;
use crate::store_error_text::store_error_text;

pub(crate) fn commit_application_shutdown_command(
    database: Option<StateDatabase>,
    shutdown: StoredApplicationShutdown<crate::config::StoredUserPreferences>,
) -> Task<Message> {
    Task::perform(
        async move {
            let database = match database {
                Some(database) => Some(database),
                None if shutdown.user_preferences.is_some() => Some(
                    StateDatabase::open(crate::config::default_state_database_path())
                        .map_err(store_error_text)?,
                ),
                None => None,
            };
            let Some(database) = database else {
                if matches!(
                    shutdown.browser_session,
                    bennu_state::StoredBrowserSessionShutdown::Skip
                ) {
                    return Ok(());
                }
                return Err("state database is unavailable during application shutdown".to_owned());
            };
            tokio::task::spawn_blocking(move || database.commit_application_shutdown(shutdown))
                .await
                .map_err(|error| format!("application shutdown worker failed: {error}"))?
                .map_err(store_error_text)
        },
        Message::ApplicationShutdownPersisted,
    )
}
