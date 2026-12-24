use std::path::PathBuf;

use crate::task::Task;

use super::FileBrowser;
use crate::commands::{
    busiest_directories_command, configure_search_paths_command, search_path_configuration_command,
    search_path_directory_chooser_command,
};
use crate::model::{
    Message, SearchPathConfigureRequest, SearchPathEntryKind, SearchServiceDiagnostic,
};

impl FileBrowser {
    pub(super) fn refresh_search_path_configuration(&self) -> Task<Message> {
        search_path_configuration_command()
    }

    pub(super) fn accept_search_path_configuration(
        &mut self,
        outcome: Result<
            (
                file_search::VersionedSearchPathPreferences,
                file_search::SearchPathConfigurationStatus,
            ),
            SearchServiceDiagnostic,
        >,
    ) -> Task<Message> {
        match outcome {
            Ok((snapshot, status)) => {
                let stale = self
                    .search_service
                    .path_settings
                    .is_stale_revision(snapshot.revision);
                let request = self.search_service.path_settings.accept_snapshot(snapshot);
                if !stale {
                    self.update_search_path_configuration_status(status);
                }
                configure_search_path_request(request)
            }
            Err(diagnostic) => {
                self.search_service
                    .path_settings
                    .accept_refresh_failure(diagnostic.technical_detail);
                Task::none()
            }
        }
    }

    pub(super) fn accept_search_path_configuration_applied(
        &mut self,
        outcome: Result<
            (
                file_search::VersionedSearchPathPreferences,
                file_search::SearchPathConfigurationStatus,
            ),
            SearchServiceDiagnostic,
        >,
    ) -> Task<Message> {
        match outcome {
            Ok((snapshot, status)) => {
                let stale = self
                    .search_service
                    .path_settings
                    .is_stale_revision(snapshot.revision);
                let request = self.search_service.path_settings.accept_applied(snapshot);
                if !stale {
                    self.update_search_path_configuration_status(status);
                }
                let next_configuration = configure_search_path_request(request);
                // 排除了一个文件夹之后它不该再在「变化最多」里：重读一次（界面先按草稿藏起来）。
                Task::batch([
                    next_configuration,
                    self.restart_active_search(),
                    busiest_directories_command(),
                ])
            }
            Err(diagnostic) => {
                self.search_service
                    .path_settings
                    .accept_apply_failure(diagnostic.technical_detail);
                Task::none()
            }
        }
    }

    pub(super) fn update_search_path_input(
        &mut self,
        kind: SearchPathEntryKind,
        value: String,
    ) -> Task<Message> {
        match kind {
            SearchPathEntryKind::CustomRoot => {
                self.search_service.path_settings.custom_root_input = value
            }
            SearchPathEntryKind::Exclusion => {
                self.search_service.path_settings.exclusion_input = value
            }
        }
        Task::none()
    }

    pub(super) fn commit_search_path_input(&mut self, kind: SearchPathEntryKind) -> Task<Message> {
        let path = match kind {
            SearchPathEntryKind::CustomRoot => {
                PathBuf::from(self.search_service.path_settings.custom_root_input.clone())
            }
            SearchPathEntryKind::Exclusion => {
                PathBuf::from(self.search_service.path_settings.exclusion_input.clone())
            }
        };
        if path.as_os_str().is_empty() {
            return Task::none();
        }
        self.queue_search_path(kind, path)
    }

    pub(super) fn open_search_path_directory_chooser(
        &mut self,
        kind: SearchPathEntryKind,
    ) -> Task<Message> {
        if self.search_service.path_settings.picker_in_flight.is_some() {
            return Task::none();
        }
        self.search_service.path_settings.picker_in_flight = Some(kind);
        if self
            .search_service
            .path_settings
            .picker_failure
            .as_ref()
            .is_some_and(|(failed_kind, _)| *failed_kind == kind)
        {
            self.search_service.path_settings.picker_failure = None;
        }
        search_path_directory_chooser_command(kind)
    }

    pub(super) fn accept_search_path_directory(
        &mut self,
        kind: SearchPathEntryKind,
        outcome: Result<Option<PathBuf>, String>,
    ) -> Task<Message> {
        if self.search_service.path_settings.picker_in_flight != Some(kind) {
            return Task::none();
        }
        self.search_service.path_settings.picker_in_flight = None;
        self.search_service.path_settings.picker_failure = None;
        match outcome {
            Ok(Some(path)) => self.queue_search_path(kind, path),
            Ok(None) => Task::none(),
            Err(message) => {
                self.search_service.path_settings.picker_failure = Some((kind, message));
                Task::none()
            }
        }
    }

    pub(super) fn refresh_busiest_directories(&self) -> Task<Message> {
        busiest_directories_command()
    }

    pub(super) fn accept_busiest_directories(
        &mut self,
        outcome: Result<file_search::BusiestDirectories, String>,
    ) -> Task<Message> {
        self.search_service.busiest_directories = Some(outcome);
        Task::none()
    }

    /// 「变化最多的文件夹」里点了排除：同手动加一个排除位置；不碰正在输入的框。
    pub(super) fn exclude_busy_folder(&mut self, path: PathBuf) -> Task<Message> {
        let mut preferences = self.search_service.path_settings.draft.clone();
        if !preferences.exclusions.contains(&path) {
            preferences.exclusions.push(path);
        }
        self.queue_search_path_preferences(preferences)
    }

    pub(super) fn remove_search_path(
        &mut self,
        kind: SearchPathEntryKind,
        path: PathBuf,
    ) -> Task<Message> {
        let mut preferences = self.search_service.path_settings.draft.clone();
        match kind {
            SearchPathEntryKind::CustomRoot => preferences
                .custom_roots
                .retain(|candidate| candidate != &path),
            SearchPathEntryKind::Exclusion => preferences
                .exclusions
                .retain(|candidate| candidate != &path),
        }
        self.queue_search_path_preferences(preferences)
    }

    pub(super) fn retry_search_path_configuration(&mut self) -> Task<Message> {
        let status_failed = self
            .search_service
            .confirmed_status
            .as_ref()
            .and_then(|service| service.index_status.as_ref())
            .is_some_and(|index| {
                matches!(
                    index.path_configuration.phase,
                    file_search::SearchPathConfigurationPhase::Failed { .. }
                )
            });
        if self.search_service.path_settings.apply_in_flight
            || (self.search_service.path_settings.failure.is_none() && !status_failed)
            || !self
                .search_service
                .path_settings
                .request_retry_after_refresh()
        {
            return Task::none();
        }
        search_path_configuration_command()
    }

    fn queue_search_path(&mut self, kind: SearchPathEntryKind, path: PathBuf) -> Task<Message> {
        if !path.is_absolute() {
            self.search_service.path_settings.failure =
                Some(tr!("Search locations must be absolute paths"));
            return Task::none();
        }
        let mut preferences = self.search_service.path_settings.draft.clone();
        let paths = match kind {
            SearchPathEntryKind::CustomRoot => &mut preferences.custom_roots,
            SearchPathEntryKind::Exclusion => &mut preferences.exclusions,
        };
        if !paths.contains(&path) {
            paths.push(path);
        }
        if self
            .search_service
            .path_settings
            .picker_failure
            .as_ref()
            .is_some_and(|(failed_kind, _)| *failed_kind == kind)
        {
            self.search_service.path_settings.picker_failure = None;
        }
        match kind {
            SearchPathEntryKind::CustomRoot => {
                self.search_service.path_settings.custom_root_input.clear()
            }
            SearchPathEntryKind::Exclusion => {
                self.search_service.path_settings.exclusion_input.clear()
            }
        }
        self.queue_search_path_preferences(preferences)
    }

    /// 正文开关和位置是同一份配置：改它也是发一次配置请求，由服务切换。
    pub(super) fn toggle_search_content_indexing(&mut self) -> Task<Message> {
        let mut preferences = self.search_service.path_settings.draft.clone();
        preferences.content_indexing_enabled = !preferences.content_indexing_enabled;
        self.queue_search_path_preferences(preferences)
    }

    fn queue_search_path_preferences(
        &mut self,
        preferences: file_search::SearchPathPreferences,
    ) -> Task<Message> {
        configure_search_path_request(self.search_service.path_settings.queue(preferences))
    }

    pub(super) fn update_search_path_configuration_status(
        &mut self,
        status: file_search::SearchPathConfigurationStatus,
    ) {
        if let Some(index_status) = self
            .search_service
            .confirmed_status
            .as_mut()
            .and_then(|service| service.index_status.as_mut())
        {
            index_status.path_configuration = status;
        }
    }
}

fn configure_search_path_request(request: Option<SearchPathConfigureRequest>) -> Task<Message> {
    request
        .map(configure_search_paths_command)
        .unwrap_or_else(Task::none)
}

#[cfg(test)]
mod tests {
    use file_search::{SearchPathPreferences, VersionedSearchPathPreferences};

    use crate::app::FileBrowser;
    use crate::config::default_user_config;

    #[test]
    fn the_content_switch_sends_the_loaded_configuration_with_content_flipped() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser
            .search_service
            .path_settings
            .accept_snapshot(VersionedSearchPathPreferences {
                revision: 4,
                preferences: SearchPathPreferences::default(),
            });

        assert!(browser.toggle_search_content_indexing().units() > 0);

        let settings = &browser.search_service.path_settings;
        assert!(settings.apply_in_flight);
        assert!(!settings.draft.content_indexing_enabled);
        assert_eq!(
            settings.draft.custom_roots,
            Vec::<std::path::PathBuf>::new()
        );
    }

    /// 「变化最多的文件夹」里点排除：加进排除位置、发配置；它和它下面的马上不再列出；
    /// 正在输入的排除路径不动。
    #[test]
    fn excluding_a_busy_folder_adds_it_and_hides_it_at_once() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser
            .search_service
            .path_settings
            .accept_snapshot(VersionedSearchPathPreferences {
                revision: 4,
                preferences: SearchPathPreferences::default(),
            });
        browser.search_service.path_settings.exclusion_input = "/home/me/half".to_owned();
        let busy = std::path::PathBuf::from("/home/me/build");

        assert!(browser.exclude_busy_folder(busy.clone()).units() > 0);

        let settings = &browser.search_service.path_settings;
        assert!(settings.apply_in_flight);
        assert_eq!(settings.draft.exclusions, [busy.clone()]);
        assert_eq!(settings.exclusion_input, "/home/me/half");
        assert!(!settings.offers_busy_folder(&busy));
        assert!(!settings.offers_busy_folder(&busy.join("obj")));
        assert!(settings.offers_busy_folder(std::path::Path::new("/home/me/build-cache")));
    }
}
