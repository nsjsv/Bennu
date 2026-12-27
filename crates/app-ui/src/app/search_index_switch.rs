//! 设置「索引」页的总开关：开着时先弹确认，确认后停服务、删库；关着时直接开。

use crate::task::Task;

use super::FileBrowser;
use crate::commands::{
    ensure_search_service_command, search_path_configuration_command, turn_off_search_index_command,
};
use crate::config::UserConfig;
use crate::model::{Message, SearchServiceState};

impl FileBrowser {
    /// 开关的运行状态只从配置来：造浏览器时一次，启动读完配置文件后再一次，之后只由开关改。
    /// 开着就拉服务、问状态。
    pub(super) fn search_service_as_configured(
        config: &UserConfig,
    ) -> (SearchServiceState, Task<Message>) {
        if !config.search_index_enabled {
            return (SearchServiceState::turned_off(), Task::none());
        }
        let mut service = SearchServiceState::new();
        let request = service.begin_initial_status_request();
        (service, ensure_search_service_command(request))
    }

    pub(super) fn press_search_index_switch(&mut self) -> Task<Message> {
        let Some(start) = self.search_service.press_power_switch() else {
            return Task::none();
        };
        self.user_config.search_index_enabled = true;
        // 先存开关再拉服务：服务的 unit 启动前看配置文件里的开关（`ExecCondition`），还写着关时
        // 它跳过这次启动。位置设置要问服务，等它起来再读。
        self.persist_app_config_command()
            .chain(ensure_search_service_command(start))
            .chain(search_path_configuration_command())
    }

    pub(super) fn cancel_search_index_turn_off(&mut self) -> Task<Message> {
        self.search_service.cancel_turn_off();
        Task::none()
    }

    pub(super) fn confirm_search_index_turn_off(&mut self) -> Task<Message> {
        if !self.search_service.confirm_turn_off() {
            return Task::none();
        }
        self.user_config.search_index_enabled = false;
        // 已知标签的订阅关着时撤掉，不会再推空列表来清它。
        self.known_tags = Default::default();
        self.relist_tags();
        Task::batch([
            self.persist_app_config_command(),
            turn_off_search_index_command(),
        ])
    }

    pub(super) fn accept_search_index_turned_off(
        &mut self,
        outcome: Result<(), String>,
    ) -> Task<Message> {
        if let Err(error) = &outcome {
            tracing::warn!(
                target: "app_ui::search_service",
                event = "search_index_turn_off_failed",
                error = %error,
                "could not stop the search service and remove its index"
            );
        }
        self.search_service.accept_turn_off_outcome(outcome);
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use crate::app::FileBrowser;
    use crate::config::default_user_config;
    use crate::model::IndexPower;

    #[test]
    fn turning_indexing_off_asks_first_then_saves_and_forgets_the_known_tags() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.known_tags.tags = vec![file_core::Tag {
            name: file_core::TagName::parse("work").unwrap(),
            color: file_core::TagColor::default(),
        }];

        assert_eq!(browser.press_search_index_switch().units(), 0);
        assert_eq!(browser.search_service.power, IndexPower::ConfirmingTurnOff);
        assert!(browser.user_config.search_index_enabled);

        assert!(browser.confirm_search_index_turn_off().units() > 0);
        assert_eq!(browser.search_service.power, IndexPower::TurningOff);
        assert!(!browser.user_config.search_index_enabled);
        assert!(browser.known_tags.tags.is_empty());
    }

    #[test]
    fn a_browser_started_with_indexing_off_turns_it_on_without_asking() {
        let mut config = default_user_config();
        config.search_index_enabled = false;
        let (mut browser, _) = FileBrowser::new(config);
        assert!(browser.search_service.is_off());

        assert!(browser.press_search_index_switch().units() > 0);

        assert_eq!(browser.search_service.power, IndexPower::On);
        assert!(browser.user_config.search_index_enabled);
    }
}
